# contact-hub-sdk

Python SDK for Contact Hub plugins (plugin API v1.17.0, `docs/plugin-api.md`). It speaks the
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
database schema 15 stay unchanged; API1.8 registry is 125 core-to-plugin methods
plus three host services. This protocol foundation activates no native/App/UI work.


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


API 1.8 adds the source-only group photo foundation: `group.preview_photo`
(core → plugin,60s) and `sources.group_photo` (plugin → core,30s), neither with
progress. The exact closed upload declaration is
`{"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576}`.
Only this object grants support; true, arbitrary objects and coerced literals do
not. The known schema property does not inherit generic Flag's open object policy.
Use `group_photo_upload_supported` for this declaration, then independently gate
actual host/plugin API1.8+, methods, account and runtime source ownership.

The five new closed types are generated in `types`; `GroupPhotoUploadParams` is
in `capabilities`. `SourcesGroupPhotoResult` requires both review_context and
bytes_base64 even when null; declared null intent survives direct, known-type,
nested/container and repeated encoding. Generic dictionaries and old DTO null
policies are unchanged. `group_photo.decode_json` rejects duplicate fields and
actual raw result byte overflow; typed codecs enforce strict bounds and relations.
`group_photo.validate_parent_result` is a pure comparison to captured parent facts,
not a live-parent lookup, permit, file IO, source service or upload implementation.
The optional `PluginError.group_photo_upload_detail()` recognizes only the exact
closed version1 pre-final detail; correlation and actual settlement remain runtime
requirements. No standard error or retry semantics change.

The API1.8 amendment defined125 plugin +3 host =128 contracts. Its earlier
source foundation retained App109/nativeTelegram95 of124, API1.7/schema15 after
Verify46789813386. Frozen
`group.edit_photo` and API1.7 removal stay unchanged; this foundation neither
advertises Native upload nor activates Core/App/UI behavior. See
[ADR0068](../../docs/adr/0068-original-group-photo-upload-replacement.md).


API1.9 adds only pure `group.preview_create` (60s, no progress), boolean
`group.create.preview`, and the optional `errors.GroupCreateDetail` version1
syntax. `types.GroupPreviewCreateParams` is closed account_id/title/user_id;
the exact six-field result retains required nullable user_label/kind/TTL through
known-type, nested/container and repeated encoding. True can_create requires all
supported observations; TTL is strict nonnegative int32 and title <=128 UTF-16
units. Frozen group.create and unrelated/photo codecs keep their old policies.

`group_create.decode_json` and the preview envelope helpers reject duplicate keys
before generic dictionaries and count all original whitespace toward the131072
body/135168 envelope byte limits. The actual preview wire admission and handler
result paths use these checks. `declarations_supported` checks both original
initialize and plugin API1.9+ declarations, four literal true capabilities and
four method names; actual negotiated handler identities and runtime ownership
remain consumer obligations. API1.8 remains compatible for existing features,
with creation unavailable.

`decode_refusal_error/response` parse exact versioned code-paired error syntax;
`match_refusal_error/response` also require a fixed local expected safe message
(<=256UTF-8 bytes). Raw error/envelope caps4096/8192 include surrounding whitespace.
The generic `PluginError.group_create_detail()` accessor validates detail syntax
only. All these helpers return DTOs, never private settled evidence. Future Native
must settle actual original tasks and classify the original raw denial; future
Host must correlate its actual pending group.create and retain drain ownership;
future App must consume private evidence and apply its original deadline and
conditional new-row ingestion. A DTO, generic error, timeout or closed connection
cannot attest any of that work. Creation errors never authorize retry.

Registry arithmetic is126 plugin +3 host =129 contracts. Verified support remains
App116/nativeTelegram96 of125, API1.8/schema15. No Native capability, Host/Core
ownership, App or UI behavior is activated. See
[ADR0069](../../docs/adr/0069-original-group-creation.md).

API1.10 adds the pure `group.preview_join_by_link` read and literal boolean
`group.join_by_link.preview`. Both SDKs require exactly `account_id`/`link` and
exactly six result fields: `chat_id`, `title`, `about`, `kind`, `state`, `can_join`,
including required explicit nulls. Supported `eligible`/`already_member` rows
require a canonical marked PeerChannel ID, safe nonblank title, observed safe
about (empty allowed), and `supergroup`; only eligible has `can_join=true`.
Unavailable requires false and null ID/kind, with safe observed title/about or null.

`group_join` provides strict raw preview/profile envelopes, exact literal invite
validation, a separate `GroupJoinByLinkProfileResult` requiring `chat_id` and
`pending=false`, and fixed-message closed refusal syntax. `match_refusal_error`
and `match_refusal_response` accept raw/dict/typed syntax and return no private
runtime authority. Optional `errors.GroupJoinDetail` and
`PluginError.group_join_detail()` are syntax only. Original Host/Native request,
owner, sender and actual settlement checks remain independently mandatory.
Frozen `group.join_by_link` still allows absent/null `chat_id` and boolean pending;
all preexisting DTOs, registry rows and globally open errors retain their meaning.
Input is exact ASCII `https://t.me/+HASH` or `https://t.me/joinchat/HASH` (at most
2048 bytes); helpers never trim, normalize, decode, fetch or join.

Registry arithmetic is127 plugin +3 host =130 contracts, never verified support.
This source foundation activates no Native capability, Host settlement, App
adoption or UI flow. Database-schema15 and published acceptance counts stay put;
coherent cloud and runtime verification remain pending. See
[ADR0070](../../docs/adr/0070-original-group-join-by-link.md).

API1.11 adds pure `clear_history` syntax helpers and typed optional fields on
existing clear-history params/results and capability parameters. Closed final
profiles validate original proof/read/boundary scalar syntax and compare the
returned tuple before broad result projection; bare Empty is never a profile ACK.
The closed original getter helper and seven-field metadata preserve required nulls.
Ordinary getters and old clear calls retain their broad meanings. Declaration
checks require original major1/minor>=11 versions and the exact reviewed capability.
No serializable DTO or helper grants private proof ownership, expiry, dispatch or
settlement authority. No Native/Host/Core/App/UI activation or database migration
is included.


API1.14 adds `chats.preview_pinned_order` as a registered read-only method with
closed `PinnedOrderReadParams` / `PinnedOrderPreviewResult`, and pure
`pinned_order` syntax/response-correlation helpers. The existing broad setter
keeps open params, optional omitted/null/string folders and default empty/null
optional ACK compatibility. Reviewed requests require explicit folder null,
unique2..64 canonical peer IDs, an original proof/read tuple and the exact
non-null `pinned_order` ACK; raw validation runs before generic projection.
Required nullable preview fields survive typed wrappers and repeated encoding.
The exact capability object and both original registered methods must be present
before reviewed support can be advertised; helpers never issue authority.
Registry arithmetic is128 plugin +3 host =131 contracts; verified feature counts
and database-schema16 are unchanged. See [ADR0075](../../docs/adr/0075-original-pinned-order.md).


API1.15 adds read-only `folders.preview_rules` and pure `folder_rules`
syntax/correlation helpers. `FolderRulesPreviewResult` requires nullable
folder/proof/read fields even when unsupported; supported `EditableFolder`
requires closed strict original `reference_counts` (included/pinned/excluded
integers0..4096), safe title<=4KiB UTF-8 and the exact supported selector.
Five categories use canonical contacts/non_contacts/groups/channels/bots order;
three exclusions use strict booleans. `RuleChanges` emits only1..4 supplied
editable fields, never defaults/nulls, peer arrays or read-only counts.

Both actual registered Plugin/Connection boundaries check original raw duplicates
before map collapse and ACKs before Empty projection. Supported preview IDs match
the original request and selector; reviewed finals require the exact non-null
`folder_rules` ACK matching the original detached review tuple. The original
major1/minor>=15 versions, folders+folders.matching, literal preview flag, exact
review_profile1/four-field capability and both registered methods are required.
Broad unreviewed FolderRules, optional peer arrays, defaults/nullable members,
default Empty and absent/optional-null legacy ACKs stay compatible; a present
non-null extension validates with duplicate protection. Required nulls survive
typed wrappers and repeated encoding. Bodies<=128KiB, frames<=132KiB.

These DTOs do not establish original target/reference facts, changed-only
comparison, proof, native preservation, receive or work authority. Original
Native/Host checks remain required. Every error after possible mutation
publication, including genuine RPC errors, remains unknown/retry_safe:false;
there is no new error/status extension. Registry129 plugin +3 host =132 is
candidate syntax arithmetic only; verified App140/native106 of128/API1.14/schema16
remains unchanged. See [ADR0076](../../docs/adr/0076-original-folder-rules.md).

### Original current-account sign-out syntax (API1.16)

`T.SignOutReadParams`, `T.SignOutPreviewResult`, `T.SignOutProfileParams`,
`T.SignOutProfileResult` and `contact_hub_sdk.sign_out` define strict syntax and
original scalar correlation only. `account.preview_sign_out` requires original
API1.16, both registered methods and exact `sign_out.preview:true` plus the closed
`disable_cleanup_on_ack` profile in ADR0077. Unsupported preview fields must be
present and null; supported safe self labels and the original tuple are required.
No cached identity, constructed DTO or Empty return grants sign-out authority.

Actual Plugin/Connection paths validate raw duplicate ancestors and capture the
original read/final tuple before awaiting a handler. Reviewed ACK must match that
tuple. Existing unreviewed AccountParams/Empty typed-default/optional-null ACK stays
compatible; a declared non-null extension is validated before broad projection.
Original remote acknowledgement, exact local cleanup and source-bound auth_required
must complete before a native implementation may return combined success.

`T.SignOutSecretsDeleteParams` is the closed optional original-purpose syntax for
`secrets.delete`: `sign_out` carries proof/read/final IDs, while the callback's own
ID keeps normal SDK string/numeric RequestId semantics. A present null extension
is invalid. Known key syntax never grants a captured-key/generation cleanup right:
only the actual Host original final/continuation can authorize it. Ordinary legacy
callback behavior remains unchanged. No logout/lifecycle/file/secret operation is
implemented or executed by this typed foundation; conformance logout stays skipped.
Registry130 plugin +3 host =133 is arithmetic only. Verified baseline remains
App144/native108of129/API1.15/schema16 pending implementation/source reviews/coherent
Actions/visible captures. No real-account behavior is claimed.
