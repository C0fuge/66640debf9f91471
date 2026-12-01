# contact-hub-sdk

Python SDK for Contact Hub plugins (plugin API v1, `docs/plugin-api.md`). It speaks the
NDJSON JSON-RPC transport and answers `initialize`, `ping` and `shutdown`. It also manages
`account.start`/`account.stop`, checks capabilities, and turns exceptions into spec errors.
You write the handlers.

```python
from datetime import UTC, datetime

from contact_hub_sdk import FloodWait, Plugin, method, types as T


class EchoPlugin(Plugin):
    capabilities = {"send.silent": True}            # spec section 14

    async def on_account_start(self, account):       # must return fast
        account.spawn(self.connect(account))         # cancelled on account.stop

    async def connect(self, account):
        await account.status("connected", me=T.Contact(id="me", display_name="Me"))

    async def on_auth_begin(self, account, method):  # optional: interactive sign-in
        code = await account.auth.ask("code", title="Enter the code")
        await account.set_secret("session", code)
        await account.status("connected")

    @method("messages.fetch_recent")
    async def fetch_recent(self, account, p: T.MessagesFetchRecentParams):
        return T.PagedMessagesResult(messages=[])

    @method("messages.send")
    async def send(self, account, p: T.MessagesSendParams):
        if p.text == "spam":
            raise FloodWait(30)
        msg = T.Message(id="1", chat_id=p.chat_id, direction=T.Direction.OUT,
                        sent_at=datetime.now(UTC), text=p.text)
        return T.MessageResult(message=msg)


if __name__ == "__main__":
    EchoPlugin().run()
```

- DTOs, event params and method params/results are dataclasses in `contact_hub_sdk.types`.
  They are generated from `schemas/` by `tools/gen_types.py`.
- `account.<event>(...)` emits an event, for example `account.messages_upsert([...], ack=True)`.
- `contact_hub_sdk.progress(done, total)` reports `transfer.progress` and resets the timeout.
  `current_request().cancelled` tells a handler that the core cancelled its request.
- Capability-gated parameters (a `schedule_at` without `send.schedule`) are answered with
  `NOT_SUPPORTED` before your handler runs. The table is the registry's `gated_params`
  (`schemas/methods/registry.json`, `METHODS[name].gated_params`), not SDK code.
- API 1.2 adds the optional capability object parameter
  `"send.file": {"source_release": "on_success"}`. Declare it only when every source
  read, handle and task has settled before a successful `messages.send_file` response
  is serialized. `file_source_released_on_success(caps)` recognizes only that exact
  string; unknown strings keep uploads compatible but grant no promise. An error,
  cancellation or message event gives no lifetime proof. See spec §15 for the core's
  additional ownership/reference checks before any managed-copy removal.
- API 1.3 adds `Folder.kind` (`custom` by default), `matching` (`generic` by default),
  and the sole semantic-null exception `Folder.is_shared`: omission defaults to `False`,
  explicit `None` means unknown and is sent as JSON `null`. Typed folders and
  `from_wire(T.Folder, raw)` preserve this through repeated `to_wire` calls. The SDK
  also normalizes raw folders before encoding in `folders.list`/`folders.create`
  results and `folders.synced` events (including raw dictionaries nested in typed
  wrappers and startup notifications); encoding a typed wrapper containing raw
  folders also normalizes those known positions before its first encoding.
  Generic dictionaries and `ext` still omit
  `None`; a raw dictionary already passed through generic `to_wire` has lost null
  intent and cannot recover it. Unknown enum strings remain literal.
  This foundation enables no native folder handler or mutation rights. A future
  Telegram handler must gate **both** `folders` and `folders.matching` on the actual
  `Plugin.core_api_version` major 1, minor >= 3, refusing older/invalid direct calls
  before IO. Major 1 handshake compatibility stays unchanged.
- Updates of `Conversation`, `Topic` and `Message` are merged by the core: set only the
  fields that changed; a field left `None` is not sent and means "unchanged" (spec 8.4).
- `account.settings` already holds the `settings_schema` defaults from `plugin.json`.
- Names outside the registry must be vendor methods, `@method("x-<plugin-id>.<name>")`.
- Plugin -> core requests (`account.set_secret`, `ack=True` events) time out after the
  registry's `default_timeout_seconds` (`Plugin.request_timeout`) with `RpcTimeout`.

## Testing a plugin

`contact_hub_sdk.testing.FakeCore` plays the core against your plugin process: it fills
settings defaults, acks events, stores secrets, and fails the test on protocol errors
or events for accounts that are not started.

```python
from contact_hub_sdk.testing import FakeCore

def test_send(tmp_path):
    with FakeCore(["python", "-m", "my_plugin"], plugin_dir=PLUGIN_DIR, tmp=tmp_path) as core:
        core.start(secrets={"session": "s"})       # initialize + account.start
        core.event("status", state="connected")
        sent = core.call("messages.send", {"account_id": core.account_id, "chat_id": "c1", "text": "hi"})
        assert sent["message"]["text"] == "hi"
        assert core.shutdown() == 0
```

`call()` returns the result or raises `PluginError`; `error()` returns the raw error
object; `event(name, **match)` waits for an event; with `auto_answer=False`,
`request()` and `answer()` let a test answer `secrets.set` itself. Pass
`check=schema_check("path/to/schemas")` to validate every frame (needs `jsonschema`).

SDK tests: `uv run --group dev pytest` (from `sdk/python`).

API 1.4 adds optional `members.preview_invite`, registered under the boolean
`members.invite.preview` capability. Its params/result are closed objects; all
result fields are required, including explicit null `title`, `user_label`, `kind`.
Raw results returned by this exact handler and typed/from_wire-known-type DTOs
preserve those nulls across encoding. A plain untyped dict passed through generic
`to_wire` first loses null intent and is rejected as a missing-field result.
Other null policies and the existing Folder special handling stay unchanged.
Implementers must gate advertising/acceptance on actual core API major 1/minor >=4
and all three members capabilities; the SDK registry supplies the primary key,
not platform proof or native/App activation. API 1.3 functionality stays compatible.

API 1.5 adds optional `members.preview_ban` under boolean `members.ban.preview`.
Its closed params are exactly `account_id`, `chat_id`, `user_id`. Its closed result
requires `chat_id`, `user_id`, `title`, `user_label`, `kind`, `state`, `can_set`:
`title`/`user_label` are string or null, `kind` is `supergroup` or null, `state` is
`member`, `permanently_banned` or `unavailable`, and `can_set` is boolean.
The same scoped required-null encoding preserves `title`, `user_label`, `kind`;
other DTO policies stay unchanged. Implementers must gate advertising/acceptance
on actual core API major 1/minor >=5, negotiated methods, and `members`,
`members.ban`, literal boolean `members.ban.preview`. Registry/declaration checks
supply the primary key and require its handler; they supply no platform proof.
API 1.4 peers retain existing features. The frozen `members.ban` contract stays
unchanged; no native handler, App or UI is enabled by this foundation.


API 1.6 adds optional `members.preview_admin` under boolean
`members.admin.preview`. Params are exactly `account_id`, `chat_id`, `user_id`.
The closed result has eleven required fields: `chat_id`, `user_id`, `title`,
`user_label`, `kind`, `state`, `rights`, `grantable`, `rank`, `can_set`, `can_demote`.
Six nullable observations (`title`, `user_label`, `kind`, `rights`, `grantable`,
`rank`) retain explicit null across raw exact-handler results, typed/known-type
results, nested typed wrappers and repeated encoding. An untyped dictionary
encoded before its type is known still loses null intent and is rejected.
`kind` is closed `supergroup | null`, `state` is closed `member | admin | unavailable`.
`AdminRights` contains exactly eight required booleans: `change_info`,
`delete_messages`, `ban_users`, `invite_users`, `pin_messages`, `add_admins`,
`manage_call`, `manage_topics`. `rights`/`grantable` are that observation or null;
no unknown key, scalar coercion or implicit default is accepted.

Implementers must gate advertising/acceptance on actual core API major 1/minor
>=6, registered/negotiated preview/setter methods, all three exact boolean keys
`members`, `members.admin`, `members.admin.preview` and the original connected
nonreconnecting running account/plugin. SDK registry/declaration checks supply
only the primary key and require its handler. They supply no platform/native/App
proof or automatic setter authority. API 1.5 peers retain their existing features.
The frozen `members.set_admin` signature/result, all prior DTO null policies and
database schema 15 stay unchanged; the registry is 124 core-to-plugin methods
plus two host services. This protocol foundation activates no native/App/UI work.


API 1.7 adds optional pure `join_requests.preview_answer`, boolean capability
`join_requests.preview`, timeout 60 s. Params are EXACT `account_id`, `chat_id`,
`user_id`; result is EXACT ten required fields: `chat_id`, `user_id`, `title`,
`user_label`, `kind`, `state`, `requested_at`, `about`, `can_approve`, `can_decline`.
The five nullable observations (`title`, `user_label`, `kind`, `requested_at`,
`about`) preserve explicit null through raw exact-handler results, typed/known-type
results, nested typed wrappers/containers and repeated encoding. `requested_at`
is the existing RFC3339 Timestamp (`datetime | None` in Python), never Unix
milliseconds; `about` is literal request bio. Kind is closed `supergroup | null`,
state is closed `pending | already_member | unavailable`, action fields are strict
booleans. Both new objects reject unknown or missing fields. No link/hash/proof
fields are returned; untyped encoding that already erased nulls is invalid.

Implementers must gate advertising/acceptance on actual core API major 1/minor
>=7, compatible advertised version, all three actually registered/negotiated
`join_requests.list`, `join_requests.preview_answer`, `join_requests.answer`,
both exact boolean keys `join_requests`, `join_requests.preview` and the original
enabled connected nonreconnecting running account/plugin. SDK registry/declaration
checks supply the primary key and require its handler; native/App implementations
must enforce the additional gates. Preview/capability registration alone supplies
no answer authority. API 1.6 peers retain existing features. The frozen list and
answer signatures/results, existing capability meanings, old DTO null policies,
database schema 15 and verified support counts stay unchanged. No native/App/UI
feature is activated by this foundation. See [ADR0066](../../docs/adr/0066-original-group-join-requests.md).
