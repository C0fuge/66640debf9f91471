"""Actual SDK lifecycle + isolated SQLite filesystem-holder regression SOURCES.

These tests make no remote logout claim: the small registered handler exercises
only the local capability under a real original AccountStart/final context. The
separate Native sender fixture must establish genuine LoggedOut before using it.
Do not execute/import locally; coherent changed-source Actions owns execution.
"""
import asyncio
import copy
import json
import os
from dataclasses import replace
from pathlib import Path

import pytest
from contact_hub_sdk import Plugin, current_request, errors as rpc, method
from contact_hub_sdk.transport import Connection, encode_frame

from telegram_plugin import sign_out_session as owned
from telegram_plugin.session import disconnect, make_client, session_path

CAPABILITY = {"review_profile":1,"scope":"current_authorization",
              "local_suspend":"disable_cleanup_on_ack","future_auth_token":"discard"}
PROOF = "a" * 64


class Guard:
    def __init__(self, account):
        self.account, self.ctx, self.valid = account, current_request(), True

    def check(self):
        assert current_request() is self.ctx
        if not self.valid or self.account.plugin.accounts.get(self.account.id) is not self.account:
            raise rpc.Unavailable()


class LocalPlugin(Plugin):
    api_version = "1.16.0"
    capabilities = {"sign_out": CAPABILITY, "sign_out.preview":True}

    async def on_account_start(self, account):
        path = session_path(account.state_dir)
        client = make_client(path, 1, "0" * 32, None)
        account.data["client"] = client
        account.data["path"] = path
        account.data["owner"] = owned.bind(account, client, path)
        assert account.data["owner"] is not None

    async def on_account_stop(self, account):
        client = account.data["client"]
        # Cleanup cases already closed and sealed the original SQLite handle.
        if client.session._conn is not None:
            await disconnect(client)

    @method("messages.fetch_recent")
    async def fetch_recent(self, account, params):
        raise AssertionError("Session cleanup must not fetch messages.")

    @method("messages.send")
    async def send(self, account, params):
        raise AssertionError("Session cleanup must not send messages.")

    @method("account.preview_sign_out")
    async def preview(self, account, params):
        return {"version":1,"can_sign_out":False,"self":None,"proof_id":None,"read_id":None}

    @method("account.sign_out")
    async def final(self, account, params):
        guard = Guard(account)
        owner = account.data["owner"]
        snapshot = self.stale_snapshot if hasattr(self, "stale_snapshot") else owner.snapshot()
        lease = owner.acquire(snapshot, guard.check)
        try:
            await self.action(account, owner, lease, guard)
        finally:
            lease.close()
        return {"sign_out":{"version":1,"proof_id":PROOF,"read_id":2}}


class Fixture:
    @classmethod
    async def create(cls, root):
        self = cls()
        self.root = root / "account"
        self.root.mkdir(mode=0o700)
        self.state = self.root / "state"
        self.cache = self.root / "cache"
        self.cache.mkdir(mode=0o700)
        self.frames, self.events, self.next_id = {}, {}, 1
        self.plugin = LocalPlugin()
        self.plugin._initialized = True
        self.plugin._sign_out_core_api = "1.16.0"
        self.plugin.core_api_version = (1,16,0)
        self.conn = Connection(asyncio.StreamReader(), self.write, self.plugin._on_request)
        self.plugin._conn = self.conn
        self.start_params = {"account_id":"synthetic", "settings":{}, "secrets":{},
            "state_dir":str(self.state),"cache_dir":str(self.cache),"ghost":False,
            "auto_download":{"photos":False,"videos_max_bytes":0,"files_max_bytes":0,"voice":False}}
        result = await self.call("account.start", self.start_params)
        assert result.get("result") == {}, result
        self.account = self.plugin.accounts["synthetic"]
        await asyncio.wait_for(self.account._accepted_ev.wait(), 5)
        self.path = self.state / "telegram.session"
        assert owned.bind(self.account, self.account.data["client"], self.path) is None
        return self

    async def write(self, data):
        frame = json.loads(data)
        if "id" in frame and "method" not in frame:
            self.frames[frame["id"]] = frame
            self.events[frame["id"]].set()

    async def call(self, method_name, params):
        rid = self.next_id
        self.next_id += 1
        self.events[rid] = asyncio.Event()
        await self.conn._dispatch(encode_frame({"jsonrpc":"2.0","id":rid,"method":method_name,"params":params}))
        await asyncio.wait_for(self.events[rid].wait(), 5)
        return self.frames[rid]

    async def final(self, action):
        self.plugin.action = action
        return await self.call("account.sign_out", {"account_id":"synthetic","review":{"proof_id":PROOF,"read_id":2}})

    async def close(self):
        result = await self.call("account.stop", {"account_id":"synthetic"})
        assert result.get("result") == {}, result
        assert not self.account.running and self.account.data["client"].session._conn is None


def test_original_start_bound_main_unlink_and_actual_thread_settlement(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        other = f.root / "keep-history"
        other.write_bytes(b"not a session")
        async def action(account, owner, lease, guard):
            assert f.path.read_bytes().startswith(b"SQLite format 3")
            assert not lease.completed
            await disconnect(account.data["client"])
            await asyncio.to_thread(lease.unlink)
            assert lease.completed and not f.path.exists()
            assert all(not (f.state/name).exists() for name in owned._SIDECARS)
            assert other.read_bytes() == b"not a session"
            # Completed unlink is not a new local retry grant.
            with pytest.raises(rpc.PluginError):
                lease.unlink()
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_held_lease_excludes_actual_application_path_open_and_sqlite_reopen(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            with pytest.raises(rpc.PluginError):
                session_path(f.state)
            with pytest.raises(rpc.PluginError):
                make_client(f.path, 1, "0" * 32, None)
            with pytest.raises(rpc.PluginError):
                lease.unlink()  # Original SQLite handle is still live.
            await disconnect(account.data["client"])
            with pytest.raises(rpc.PluginError):
                account.data["client"].session._cursor()
            lease.unlink()
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


@pytest.mark.parametrize("name",owned._SIDECARS)
def test_remaining_sidecar_is_refused_and_never_deleted(tmp_path,name):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            await disconnect(account.data["client"])
            extra = f.state/name
            extra.write_bytes(b"foreign sidecar")
            with pytest.raises(rpc.PluginError):
                lease.unlink()
            assert f.path.is_file() and extra.read_bytes() == b"foreign sidecar"
            assert not lease.completed
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


@pytest.mark.parametrize("replacement",["symlink","hardlink","same_name","state"])
def test_original_namespace_or_main_replacement_never_deletes_foreign_entry(tmp_path,replacement):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            await disconnect(account.data["client"])
            if replacement == "symlink":
                f.path.rename(f.state/"retained-original")
                foreign = f.root/"foreign"
                foreign.write_bytes(b"foreign")
                f.path.symlink_to(foreign)
            elif replacement == "hardlink":
                foreign = f.state/"another-link"
                os.link(f.path,foreign)
            elif replacement == "same_name":
                f.path.rename(f.state/"retained-original")
                foreign = f.path
                foreign.write_bytes(b"foreign")
                foreign.chmod(0o600)
            else:
                f.state.rename(f.root/"old-state")
                f.state.mkdir(mode=0o700)
                foreign = f.path
                foreign.write_bytes(b"foreign")
                foreign.chmod(0o600)
            before = foreign.read_bytes()
            with pytest.raises((rpc.PluginError,OSError)):
                lease.unlink()
            assert foreign.read_bytes() == before and not lease.completed
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_absence_without_this_worker_unlink_is_not_completion(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            await disconnect(account.data["client"])
            f.path.unlink()
            with pytest.raises((rpc.PluginError,OSError)):
                lease.unlink()
            assert not lease.completed
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_fsync_failure_keeps_partial_unlink_distinct_from_positive_completion(tmp_path,monkeypatch):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            await disconnect(account.data["client"])
            def failed(_):
                raise OSError("synthetic isolated directory sync failure")
            with monkeypatch.context() as patch:
                patch.setattr(owned.os,"fsync",failed)
                with pytest.raises(OSError):
                    lease.unlink()
            assert not f.path.exists() and not lease.completed
            with pytest.raises(rpc.PluginError):
                lease.unlink()
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_issuer_replacement_revocation_and_copy_cannot_create_cleanup_grant(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        async def action(account, owner, lease, guard):
            for value in (owner,lease):
                with pytest.raises(TypeError):copy.copy(value)
                with pytest.raises(TypeError):copy.deepcopy(value)
            with pytest.raises(rpc.PluginError):
                owner.acquire(replace(lease.snapshot,issuer=object()),guard.check)
            guard.valid = False
            await disconnect(account.data["client"])
            with pytest.raises(rpc.PluginError):lease.unlink()
            assert f.path.exists() and not lease.completed
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_ordinary_close_reopens_only_same_active_original_sqlite_interval(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        account, client = f.account, f.account.data["client"]
        owner = account.data["owner"]
        before = owner.snapshot()
        await disconnect(client)
        record = owned._RECORDS[client]
        assert record.closed and not record.sealed
        assert record.last_closed_generation == before.generation
        assert client.session._conn is None and account.running
        # An active original SDK owner reserves its ordinary reconnect interval.
        with pytest.raises(rpc.PluginError):
            make_client(f.path, 1, "0" * 32, None)
        cursor = client.session._cursor()
        cursor.execute("select count(*) from sessions")
        assert cursor.fetchone()[0] == 1
        cursor.close()
        after = owner.snapshot()
        assert account is f.plugin.accounts[account.id]
        assert not record.closed and not record.sealed
        assert after.main == before.main and after.anchors == before.anchors
        assert after.generation == before.generation + 1
        assert record.last_closed_generation == before.generation
        # A fresh original interval remains supported; sealing it is final.
        async def action(current, current_owner, lease, guard):
            assert current is account and current_owner is owner
            assert lease.snapshot.generation == after.generation
            await disconnect(client)
            with pytest.raises(rpc.PluginError):
                client.session._cursor()
            lease.unlink()
            assert lease.completed
        assert "result" in await f.final(action)
        await f.close()
    asyncio.run(case())


def test_old_snapshot_cannot_acquire_cleanup_after_same_owner_reconnect(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        client, owner = f.account.data["client"], f.account.data["owner"]
        before = owner.snapshot()
        await disconnect(client)
        cursor = client.session._cursor()
        cursor.close()
        assert owner.snapshot().generation == before.generation + 1
        f.plugin.stale_snapshot = before
        reached = []
        async def action(*_):
            reached.append(True)
        result = await f.final(action)
        assert "error" in result and not reached
        assert f.path.exists() and not owned._RECORDS[client].sealed
        assert owned._RECORDS[client].space.lease is None
        await f.close()
    asyncio.run(case())


def test_stopped_or_replaced_owner_cannot_reopen_but_new_actual_start_can(tmp_path):
    async def case():
        f = await Fixture.create(tmp_path)
        old, client = f.account, f.account.data["client"]
        await f.close()  # Real SDK account.stop and actual original SQLite close.
        assert not old.running and client.session._conn is None
        with pytest.raises(rpc.PluginError):
            client.session._cursor()
        # The closed original handle is not an everlasting namespace veto.
        result = await f.call("account.start", f.start_params)
        assert "result" in result
        new = f.plugin.accounts["synthetic"]
        await asyncio.wait_for(new._accepted_ev.wait(), 5)
        assert new is not old and new.data["client"] is not client
        assert new.data["owner"] is not None
        new.data["owner"].snapshot()
        with pytest.raises(rpc.PluginError):
            client.session._cursor()
        assert f.path.exists()
        f.account = new
        await f.close()
    asyncio.run(case())
