# Contact Hub plugin API, version 1.20.0

This is the public contract between the Contact Hub core (the "host") and a
messenger plugin. It is self-contained: with this document and the JSON Schemas in
`schemas/` you can write a plugin for any platform (Discord, Signal, Slack, Matrix,
…) in any language, without reading core code.

The words MUST, SHOULD and MAY are used as in RFC 2119.

Contents

1. Model and vocabulary
2. Transport and framing
3. Manifest and discovery
4. Lifecycle
5. Multi-account addressing
6. Settings and secrets
7. Interactive auth
8. Conventions: ids, timestamps, text offsets, nullability, extensions
9. Data model (DTOs)
10. Events (plugin → core)
11. Requests (core → plugin)
12. Requests (plugin → core)
13. Errors
14. Capabilities
15. Media, files and transfers
16. Backpressure and batching
17. Ghost mode
18. Versioning and stability
19. Trust model
20. Checklist for a new plugin

Version 1.1.0 adds the optional single-dialog read `chats.get` and its capability `chat.get`.
Version 1.2.0 adds the optional `send.file.source_release` capability parameter.
Only its exact `on_success` value promises source-read settlement before a successful
`messages.send_file` response (§15). It adds no method, DTO or RPC parameter and
does not change upload support or source ownership for peers without the promise.

Version 1.3.0 adds typed `Folder.kind` / `Folder.matching`, the `folders.matching`
capability, and the semantic-null exception `Folder.is_shared`: omitted still
means false, explicitly null means unknown. All existing method/event signatures
and major-version compatibility remain unchanged; this representation alone does
not enable native folder handlers, dynamic observations, UI, or mutation rights.

Version 1.4.0 adds the optional pure read `members.preview_invite`, its boolean
`members.invite.preview` capability, and the exact required-null result in §11.18.

Version 1.5.0 adds the optional pure read `members.preview_ban`, its boolean
`members.ban.preview` capability, and the exact required-null result in §11.18.

Version 1.6.0 adds the optional pure read `members.preview_admin`, its boolean
`members.admin.preview` capability, and the exact required-null result and bounded
`AdminRights` observation in §11.18.

Version 1.7.0 adds the optional pure read `join_requests.preview_answer`, its
boolean `join_requests.preview` capability, and five required-null observations
in §11.18. The frozen join-request list/answer contracts stay unchanged.
Database schema remains 15. API1.7 added no host service.
Existing signatures, capabilities and major 1 compatibility remain unchanged.
API 1.6 peers retain existing features without the new preview; this protocol
foundation alone enables no native handler or App/UI operation.

Version 1.8.0 adds closed `group.preview_photo` (core → plugin, 60 s) and
`sources.group_photo` (plugin → core, 30 s), both without progress and gated by
`group.photo.upload`. Only the exact closed object in §14 grants this subset.
The API1.8 amendment brought the registry to **125 core-to-plugin methods + 3 host services = 128**;
these were contract counts. Its verified baseline was App109/nativeTelegram95
of124, API1.7/database-schema15 after Verify46789813386. That source foundation
activates no Core source service, Native capability, App or UI upload. Existing
removal contracts and optional-path semantics remain unchanged. See
[ADR0068](adr/0068-original-group-photo-upload-replacement.md).

Changes since the first draft (before the 1.0.0 freeze). Merge-updated DTOs
(`Conversation`, `Topic`, `Message`) lost their on-wire defaults: every non-required
field is nullable and absent means *unchanged* (§8.4). `ErrorCode` and the numeric
code are open enums (§13). The method registry carries the capability-gated
parameters (`gated_params`) and `default_timeout_seconds` (§4.6, §12, §14.2).
Lifecycle corner cases are written down: version mismatch and requests before
`initialize` (§4.1), duplicate `account.start`, event ordering around the
`account.start` reply, `disconnected` before the `account.stop` reply (§4.2), EOF with
requests in flight (§2.5), echoes of core-initiated changes (§10.1), settings
defaults (§6.1), installation (§3.4), vendor methods (§12.3), local search (§11.4).

---

Version 1.10.0 adds the pure closed `group.preview_join_by_link` read and literal
boolean `group.join_by_link.preview`, plus optional closed version1
`error.data.group_join` refusal syntax. The registry contains **127 core-to-plugin
+ 3 host = 130 contracts**; this is arithmetic, never verified support. All 129
previous registry rows and existing method/DTO meanings stay unchanged, including
the globally open frozen `group.join_by_link`. Database-schema15 is unchanged.
This source foundation activates no Native advertisement, Host settlement, App
adoption or UI flow; coherent cloud/runtime acceptance remains pending.
See [ADR0070](adr/0070-original-group-join-by-link.md).

Version 1.11.0 adds optional typed review/acknowledgement fields to the existing
open `chats.clear_history` contract and optional `chat.clear.review_profile`.
The reviewed declaration is exactly `{revoke:false,review_profile:1}` with literal
integer1, both actual API versions major1/minor>=11, literal `chat.get:true`, and
both registered `chats.get`/`chats.clear_history` identities. Older declarations
omit this profile. No RPC, capability key or inventory row is added.
`schemas/clear_history.json` and both SDKs expose separate closed profile codecs:
all five final params, three original review values, the exact typed ACK, and the
seven-field `Conversation.ext.telegram.clear_history` matrix. Required semantic
nulls survive serialization. Original getter authority additionally requires the
closed raw `{account_id,chat_id,topic_id:null}` helper; ordinary getters stay open.
Strict raw integer/duplicate validation runs before generic decoding. These pure
validators establish syntax and scalar equality only; private original read/run
correlation, proof issuance/consumption, deadlines and actual acknowledgement
ownership remain the responsibility of runtime consumers. This foundation adds
no Native/Host/Core/App/UI activation, deletion or database-schema16 migration.
See [ADR0071](adr/0071-original-whole-chat-history-clear.md).

Version 1.12.0 adds the optional **reviewed own name/bio** profile on existing
`profile.get` and `profile.update`, without another method/capability key or DB
migration. The registry remains **127 plugin + 3 host = 130 contracts**. Activate
only with actual initialize/plugin API major1/minor>=12, both registered handlers,
`profile:true` and exactly
`profile.edit:{review_profile:1,fields:["first_name","last_name","bio"]}`.
A legacy literal `profile.edit:true` retains its broad meaning and grants no
reviewed profile. Dedicated codecs in `schemas/profile_update.json`,
`ch_protocol::profile_update` and Python `profile_update` validate original bytes
before generic projection. This source foundation activates no Native/Host/App/UI
feature, actual mutation, proof or verified support count. See
[ADR0073](adr/0073-original-own-profile-update.md).

Version 1.13.0 adds the optional **reviewed original chat leave** subset to
`chats.get` and `chats.leave`. Registry arithmetic remains127 plugin +3 host.
Actual original initialize/plugin versions major1/minor>=13, registered methods,
`chat.get:true` and exactly
`chat.leave:{review_profile:1,delete:false,kinds:["basicGroup","supergroup","broadcast"]}`
are required. Boolean capabilities keep their broad meaning; they grant no reviewed
leave. `schemas/chat_leave.json`, `ch_protocol::chat_leave` and Python `chat_leave`
validate syntax and scalar correlation, never runtime original ownership or human
consent. This typed foundation does not activate a Native/Host/App/UI feature,
raise verified support counts, perform a mutation or migrate the database. See
[ADR0074](adr/0074-original-chat-leave.md).

Version 1.14.0 adds read-only `chats.preview_pinned_order` and an optional
reviewed main-list subset of the existing `chats.reorder_pinned`. Registry
arithmetic is **128 plugin + 3 host = 131 contracts**. The closed syntax and
scalar correlation in `schemas/pinned_order.json`, `ch_protocol::pinned_order`
and Python `pinned_order` grant no authority. The verified baseline remains
App136/native104 of127, API1.13/schema16 until implementation, focused reviews
and coherent cloud verification complete. See [ADR0075](adr/0075-original-pinned-order.md).

Version 1.15.0 adds read-only `folders.preview_rules` and an optional reviewed
subset of the frozen broad `folders.set_rules`. Registry arithmetic is
**129 plugin + 3 host = 132 contracts**. The closed syntax in
`schemas/folder_rules.json`, `ch_protocol::folder_rules` and Python `folder_rules`
grants no original authority. This typed source foundation activates no
Native/Host/App/UI feature and promotes no verified count: the verified baseline
remains App140/native106 of128, API1.14/database-schema16. App144/native108 of129,
API1.15/schema16 is candidate arithmetic only. See
[ADR0076](adr/0076-original-folder-rules.md).

Version 1.16.0 adds read-only `account.preview_sign_out` and an optional original
reviewed subset of `account.sign_out`, plus a purpose-specific optional extension
on the existing `secrets.delete` callback. Registry arithmetic is **130 plugin +
3 host =133 contracts**. Syntax in `schemas/sign_out.json`, `ch_protocol::sign_out`
and Python `sign_out` grants no logout, lifecycle or cleanup authority. The verified
baseline is App144/native108of129/API1.15/schema16; App148/native110of130/API1.16
is candidate arithmetic only. No Native/Host/App/UI implementation is activated
by this typed seam. See [ADR0077](adr/0077-original-account-sign-out.md).

Version 1.19.0 adds the optional boolean `send.schedule_file` capability for
a single scheduled attachment through `messages.send_file`. The current
desktop uses this path only with actual Core and plugin API at least 1.19, the
literal capability `true`, and the existing file and scheduling capabilities.
The method registry and wire types remain unchanged.

The optional `media.download_bounded` capability in 1.19 enables a particular
transfer size limit on the existing `media.download` request. Ordinary
requests omit the limit and retain their previous behavior.

Version 1.20.0 adds the optional boolean `send.schedule_album` capability
to `messages.send_album` for exactly one grouped transfer to the scheduled
queue. The existing `send.album` and `send.schedule` capabilities still apply.
The desktop requires stable Core and plugin API at least 1.20 for this path.

Bundled MAX at stable API 1.20 also provides `media.download_bounded_http`
for selected attachments whose platform metadata has no size. It uses the
original complete HTTP response to prove the exact size before cache writes.

## 1. Model and vocabulary

- **Core / host**: the Contact Hub process. It spawns plugins, owns the database
  and the UI, and is the only thing a plugin talks to.
- **Plugin**: one executable per platform (`telegram`, `whatsapp`, `discord`, …),
  running as a child process of the core. One plugin process serves every account
  of its platform.
- **Account**: one signed-in identity on a platform. Identified by an
  `account_id` that the core assigns (§5).
- **Platform**: the messenger itself. The plugin's `id` names it.
- **DTO**: a JSON object a plugin emits or returns (`Message`, `Conversation`, …).
  DTOs are *raw platform truth*: the core normalises them and never asks a plugin to
  remember what it already sent.
- **Event**: a JSON-RPC notification from plugin to core.
- **Request**: a JSON-RPC request. Most go core → plugin; a few go the other way.
- **Capability**: a string key a plugin declares in `initialize`. The UI shows a
  control only when its capability is present; the core calls a method only when its
  capability is present.

The core is the single source of truth for the UI. A plugin never has to serve
reads from a local cache: it pushes data as it learns it, and answers the core's
requests from the platform.

## 2. Transport and framing

### 2.1 Channel

The transport is **JSON-RPC 2.0 over the plugin's standard streams**:

- the core writes to the plugin's **stdin**;
- the plugin writes to its **stdout**;
- the plugin's **stderr** is free-form text for logs. The core captures it to
  `logs/plugins/<plugin-id>.log`, line-buffered, and never parses it. Write anything
  you like there; write **nothing but protocol frames to stdout**. A stray
  `print()` on stdout is a protocol error and gets the plugin restarted.

Both directions carry requests, responses and notifications, so the same framing
applies to both.

### 2.2 Framing: NDJSON

One JSON-RPC message per line:

- UTF-8, no BOM.
- Exactly one JSON value per line, terminated by a single `\n` (0x0A). A `\r`
  before the `\n` is tolerated on input and never emitted.
- The JSON text itself MUST NOT contain raw newline characters; the JSON string
  escape `\n` is what carries newlines inside text. Any compliant JSON encoder does
  this already.
- Maximum frame length is **16 MiB** (16 777 216 bytes, including the newline). A
  longer line is a fatal protocol error: the receiver closes the stream. Keep event
  batches well under this (§16).
- Empty lines are ignored.
- **JSON-RPC batch arrays are not supported.** A frame whose top-level value is an
  array is answered with `INVALID_REQUEST` (-32600). Every message is its own frame.
  (Batches buy nothing here: NDJSON already streams, and one-message frames keep
  cancellation and progress correlation trivial.)
- Frames are processed in order of arrival. Requests MAY be answered out of order
  (both sides MUST tolerate that); notifications are delivered in order.

Why NDJSON rather than `Content-Length` headers (LSP style)? Every language can
produce it with "serialise, append newline, flush"; it is greppable in logs; and a
corrupt frame costs one line, not the rest of the stream.

### 2.3 JSON-RPC envelope

Standard JSON-RPC 2.0. Three message shapes:

```json
{"jsonrpc": "2.0", "id": 7, "method": "messages.send", "params": {…}}
{"jsonrpc": "2.0", "id": 7, "result": {…}}
{"jsonrpc": "2.0", "id": 7, "error": {"code": -32001, "message": "…", "data": {"code": "NOT_SUPPORTED"}}}
{"jsonrpc": "2.0", "method": "messages.upsert", "params": {…}}
```

- `id` is a number or a string, never `null`. Each side picks ids for the requests
  it sends; they only need to be unique among that side's outstanding requests. The
  core uses integers; plugins MAY use strings.
- `params` is always a JSON **object** (named parameters), never an array. It MAY be
  omitted for methods that take no parameters (`ping`, `shutdown`), but `{}` is
  equally valid.
- `result` is always a JSON object, `{}` when there is nothing to say. Never `null`.
- `error` follows §13.
- A notification has no `id` and never gets a reply.
- Any message carrying an unknown `method` is answered with `METHOD_NOT_FOUND`
  (-32601) if it is a request, or ignored if it is a notification.

### 2.4 Flow control on the pipe

The core reads stdout continuously and never stalls on it, so a plugin's writes do
not block for long. The plugin MUST likewise keep reading stdin while it is busy;
run the reader on its own task or thread. §16 describes the cooperative
backpressure built on top of this.

### 2.5 Shutdown and EOF

EOF on stdin means the core is gone: the plugin MUST exit promptly (within 5 s),
flushing nothing more than it already has. The orderly path is §4.5.

Requests still in flight at EOF: the plugin SHOULD still write the responses of
those that finish within its exit budget (the core may still be reading stdout — it
closes stdin first and reads until the plugin exits), and MAY drop the rest; it
MUST NOT wait for them. The core never closes stdin before it has read the
`shutdown` response or the shutdown grace has expired.

## 3. Manifest and discovery

### 3.1 Discovery

A plugin is a **directory** containing `plugin.json` at its top level. The core
scans, in order:

1. `<install>/plugins/*/plugin.json` (built-in plugins);
2. `$XDG_DATA_HOME/contact-hub-ng/plugins/*/plugin.json` (user plugins; default
   `~/.local/share/contact-hub-ng/plugins/`). `contact-hub-ng` is the data directory
   fixed by ADR 0001 and is the same for every platform-specific location.

A user plugin with the same `id` as a built-in one shadows it. Built-in plugins use
this same mechanism, with no private shortcuts.

### 3.2 `plugin.json`

```json
{
  "id": "discord",
  "name": "Discord",
  "version": "0.3.1",
  "api_version": "1.0.0",
  "entry": ["./venv/bin/python", "-m", "discord_plugin"],
  "icon": "icon.svg",
  "brand_color": "#5865F2",
  "multi_account": true,
  "auth_methods": ["token", "qr"],
  "settings_schema": {
    "type": "object",
    "properties": {
      "proxy": {"type": "string", "title": "SOCKS5 proxy", "default": ""},
      "token": {"type": "string", "title": "User token", "x-secret": true}
    }
  },
  "description": "Discord DMs, servers and group DMs through a user token.",
  "homepage": "https://example.org/ch-discord",
  "author": "Jane Doe",
  "license": "MIT"
}
```

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `id` | string, `^[a-z][a-z0-9_]{1,31}$` | yes | The platform id. Appears in `account_id`s, log names and `ext` namespaces. Immutable once published. |
| `name` | string | yes | Human name of the platform ("Discord"). |
| `version` | semver string | yes | The plugin's own version. |
| `api_version` | semver string | yes | The API this plugin implements (this document: `1.20.0`). Compared by major version (§18). |
| `entry` | array of strings, ≥1 | yes | argv to spawn. `entry[0]` that starts with `./` is resolved against the plugin directory; otherwise it is looked up on `PATH`. The working directory is the plugin directory. |
| `icon` | string | no | Path, relative to the plugin directory, of an SVG or PNG. |
| `brand_color` | `#RRGGBB` | yes | Used for the platform badge. |
| `multi_account` | boolean | yes | Whether the core may start more than one account on this plugin process. |
| `auth_methods` | array of strings | yes | The sign-in methods the user may pick from in `auth.begin`. Known values: `phone_code`, `password_2fa`, `qr`, `email_code`, `token`, `oauth`, `username_password`, `none`. Unknown values are shown verbatim. |
| `settings_schema` | JSON Schema object | no | The per-account settings form (§6). Omit it when there is nothing to configure. |
| `description`, `homepage`, `author`, `license` | string | no | Shown in Settings → Accounts. |
| `env` | object of string → string | no | Extra environment variables for the process. |

The schema is `schemas/manifest.json`. Unknown fields are ignored.

### 3.3 Process environment

The core spawns `entry` with the plugin directory as the working directory, the
parent's environment plus `env`, plus:

- `CH_PLUGIN_ID`: the manifest `id`;
- `CH_API_VERSION`: the API version the core speaks;
- `CH_LOG_LEVEL`: one of `error`, `warn`, `info`, `debug`, `trace` (a hint).

Nothing else is passed through the environment. Everything the plugin needs to know
arrives in `initialize` and `account.start`.

### 3.4 Installation

`entry` MUST be runnable as it stands when the core finds the manifest: the core
only spawns it, it never builds, fetches or installs anything. Whoever puts the
directory in place prepares it — the app's build for built-in plugins, `ch plugin
install` for user plugins, the developer during development (for a Python plugin
that is `uv sync`, which creates the `.venv` that `entry` points at; for Rust it is
`cargo build --release`). A plugin whose `entry[0]` does not exist or is not
executable is shown as `error` with "not installed" and the path; the core does not
retry it until the directory changes.

## 4. Lifecycle

```
core                                   plugin
 │  spawn ───────────────────────────▶  │
 │  initialize ─────────────────────▶  │
 │  ◀──────────── {api_version, capabilities}
 │  account.start(acc A) ───────────▶  │
 │  ◀──── {}            (returns fast)  │
 │  ◀──── status(A, connecting) …       │  (events stream from here on)
 │  ◀──── status(A, connected)          │
 │  ◀──── conversations.upsert(A) …     │
 │  messages.fetch_recent(A, …) ────▶  │
 │  ◀──── {messages, next_cursor}       │
 │  ping ───────────────────────────▶  │   every 15 s
 │  ◀──── {}                            │
 │  account.stop(A) ────────────────▶  │
 │  shutdown ───────────────────────▶  │
 │  ◀──── {}   then process exits       │
```

### 4.1 `initialize`

The first message on the wire, always from the core. The plugin MUST NOT send
anything before answering it (stderr logs excepted). Params and result are in §11.1.
The plugin returns the `api_version` it implements and its capabilities (§14).

Version check. The plugin answers `initialize` normally whatever `api_version` the
core states, with its own `api_version`; it MUST NOT refuse because of the version.
The core decides: if the major versions differ it sends `shutdown` and marks the
plugin incompatible in the UI (§18). An SDK MAY log a warning.

Before `initialize` has been answered the plugin answers every other *request* with
`INVALID_REQUEST` and ignores every *notification* (including `$/cancelRequest`),
logging it to stderr. A second `initialize` on the same process is also
`INVALID_REQUEST`.

### 4.2 `account.start` / `account.stop`

Per account. `account.start` carries everything the account needs: its settings,
its secrets, its private state directory and its media cache directory (§11.1).

`account.start` MUST return within its timeout **without waiting for the network**.
Connecting happens in the background; the plugin reports progress through `status`
events. Returning `{}` means "I have accepted this account and will emit `status`
for it". The first `status` event SHOULD follow within a second, even if it is just
`connecting`.

Ordering around the reply. The plugin MUST NOT send any event for an account before
its `account.start` response is on the wire; events produced while starting are
queued and sent right after the response, in order (SDKs do this). The core ignores,
with a log line, events for an `account_id` that is not started on that process.

`account.start` for an `account_id` that is already started on this process is an
error: `INVALID_PARAMS` with `data.field = "account_id"`, and the running account is
left untouched. The core never does this on purpose: to restart an account it sends
`account.stop`, waits for the response, then `account.start`.

`account.stop` tears the account down (close sockets, flush its session). The
plugin SHOULD emit `status: disconnected` for the account *before* answering, and
the core marks the account `disconnected` itself when the response arrives, so a
plugin that omits the event loses nothing. After the response the plugin MUST emit
no more events for that `account_id`; the core drops any that still arrive. Starting
the same `account_id` again later is allowed. `account.stop` for an account that is
not started answers `UNKNOWN_ACCOUNT`; the core treats that as "already stopped".

### 4.3 `ping`

The core sends `ping` every **15 s** per plugin process. The plugin MUST answer
`{}` within **10 s**, from a task that is not blocked by platform I/O. Three
consecutive misses count as a hang: the core kills and restarts the process
(§4.6). A plugin MAY include `{"busy": true}` in the result when it is in the
middle of a long operation; the core shows a spinner but treats it as alive.

### 4.4 Account states

Every account is in exactly one state, reported through the `status` event:

| state | meaning |
| --- | --- |
| `disconnected` | not started, or stopped |
| `connecting` | trying to reach the platform |
| `auth_required` | reachable, but the account must sign in (§7) |
| `connected` | live |
| `unavailable` | the platform cannot be reached at all (e.g. blocked without a VPN). The plugin keeps retrying on its own with backoff and reports `connected` when it succeeds. Never an error. |
| `error` | something the plugin cannot recover from alone; `detail` says what. The core offers "Retry", which is `account.stop` + `account.start`. |

plus a `reconnecting` flag that rides on `connecting` or `unavailable` and means
"this account was live and I am bringing it back by myself".

A plugin MUST NOT fail `account.start` just because the platform is unreachable;
that is `status: unavailable`.

### 4.5 `shutdown`

The core sends `shutdown` (no params) when the app quits or the plugin is being
disabled. The plugin stops every account, answers `{}`, and exits with status 0.
Timeline: `shutdown` → 10 s grace → `SIGTERM` → 5 s → `SIGKILL`. Answering `shutdown`
and then taking a few hundred milliseconds to exit is fine.

### 4.6 Timeouts and restart

Every core → plugin request has a timeout. If it expires the core answers its own
caller with `TIMEOUT` and sends `$/cancelRequest` (§11.0) to the plugin for that id.

| request | timeout |
| --- | --- |
| `initialize` | 30 s |
| `ping` | 10 s |
| `account.start`, `account.stop` | 30 s |
| `shutdown` | 10 s |
| `media.download`, `messages.send_file`, `messages.send_album`, `group.edit_photo`, `profile.update` with a photo | 10 min, **reset by each `transfer.progress` for that request** |
| `messages.fetch_recent`, `history.*`, `media.search`, `replies.list`, `members.list`, `chats.sync` | 120 s |
| everything else | 60 s (`default_timeout_seconds` in the registry) |

Plugin → core requests (§12) have the same default: `secrets.*` and events sent as
requests time out on the plugin's side after 60 s; the plugin then treats the call
as `TIMEOUT` and SHOULD send `$/cancelRequest`. The registry
(`schemas/methods/registry.json`, `ch_protocol::METHODS`) is the machine-readable
form of this table; the SDKs read their timeouts from it.

Restart policy. The core restarts the plugin process when it exits unexpectedly,
hangs (§4.3), or breaks framing (§2.2). Backoff is exponential: 1 s, 2 s, 4 s, …
capped at 60 s, reset after the process has been healthy for 5 min. After ten
failures in a row the core stops trying and shows the plugin as `error` with a
"Restart" button. On every restart the core re-runs `initialize` and then
`account.start` for each account that was started before the crash. Capabilities
are re-read on each `initialize`.

Requests that were in flight when the process died are answered to their callers
with `INTERNAL` ("plugin restarted"). The plugin is expected to be idempotent for
the operations the core retries (sync, fetch); the core never retries a `messages.send`
by itself.

## 5. Multi-account addressing

A plugin with `multi_account: true` may receive several `account.start` calls with
different `account_id`s and MUST serve them concurrently and independently (separate
sessions, separate state directories, separate `status`). With `multi_account:
false` the core starts at most one.

`account_id` is an **opaque, non-empty string chosen by the core**, stable for the
account's lifetime (across restarts of the app) and unique within the core. Plugins
MUST NOT parse it. (In practice it looks like `telegram` or `telegram#2`; do not
rely on that.)

**Every account-scoped request and every event carries `account_id`** as a
top-level field of `params`. The only exceptions are the process-scoped messages:
`initialize`, `shutdown`, `ping` and `$/cancelRequest`.

A request for an `account_id` that is not started is answered with
`UNKNOWN_ACCOUNT`.

## 6. Settings and secrets

### 6.1 `settings_schema`

A plugin that needs configuration describes it as **JSON Schema (draft 2020-12)**
in the manifest's `settings_schema`. The core renders a form from it with no
platform knowledge, validates the user's input against the schema, stores the
values, and hands them to the plugin in `account.start` as `settings`.

Defaults. The core fills in the `default` of every top-level property the user has
not set, so `settings` arrives complete: a plugin can read `settings.proxy` without a
fallback. Properties without a `default` that the user left empty are absent. (SDKs
apply the same defaults again from `plugin.json`, so a plugin behaves the same
under a test harness that does not.)

Supported subset for rendering: `type` ∈ `string | integer | number | boolean`,
`enum`, `title`, `description`, `default`, `minimum`, `maximum`, `minLength`,
`maxLength`, `pattern`, `format` (`uri`, `hostname`, `email`), `required`. Nested
objects and arrays are stored and passed through but rendered as a JSON text box.

Extension keywords (all optional, all prefixed `x-`):

| keyword | on | meaning |
| --- | --- | --- |
| `x-secret: true` | a string property | The value is a secret (§6.2). Rendered as a password field. |
| `x-widget` | a property | Rendering hint: `password`, `textarea`, `file`, `directory`. |
| `x-order` | a property | Integer sort key for the form. |
| `x-group` | a property | Section title to group fields under. |

### 6.2 Secrets

Secrets never live in plain settings storage:

1. Values of properties flagged `x-secret: true` are written to the **OS keyring**
   (or the core's encrypted store) by the core when the user saves the form. The
   plain settings row holds no copy.
2. At `account.start`, the core reads them back and merges them into `settings`,
   so the plugin sees one flat object with every value present. The plugin MUST NOT
   persist those values anywhere itself (not in `state_dir`, not in logs).
3. Secrets a plugin *obtains at runtime* (a session token after QR login, device
   keys, refresh tokens) go to the core through `secrets.set` (§12.1) and come back
   at every `account.start` in the separate `secrets` object. Keys are plugin-chosen
   strings; values are strings (base64 anything binary). Use `secrets.delete` on
   sign-out.
4. Session *files* that are large or that a library insists on owning (a Telethon
   `.session`) MAY live in `state_dir`, which the core never reads and never
   purges. Prefer `secrets.*` for anything that is a credential by itself.

Settings and secrets are per account. Changing settings in the UI results in
`account.stop` followed by `account.start` with the new values.

## 7. Interactive auth

Sign-in is **driven by the plugin and rendered by the core**. The core has no
per-platform sign-in UI; it draws whatever step the plugin asks for.

```
plugin ──── status(auth_required) ────────▶ core shows "Sign in" on the badge
core   ──── auth.begin{method:"phone_code"} ▶ plugin
plugin ──── auth.step{kind:"phone"} ───────▶ core renders a phone field
core   ──── auth.submit{step_id, value} ───▶ plugin calls the platform
plugin ──── auth.step{kind:"code", hint} ──▶ …
core   ──── auth.submit{…} ────────────────▶
plugin ──── auth.step{kind:"password", hint:"2FA"} ▶ …
plugin ──── status(connected) ─────────────▶ core closes the dialog
```

### 7.1 `AuthStep`

```json
{
  "flow": "sign_in",
  "step_id": "3",
  "kind": "code",
  "title": "Enter the code",
  "hint": "We sent a code to the Telegram app on your other device.",
  "placeholder": "12345",
  "can_resend": true,
  "error": null
}
```

| field | type | meaning |
| --- | --- | --- |
| `flow` | string | Which conversation this step belongs to. `sign_in` for login; `two_factor` for a password change that needs an e-mail code (`two_factor.set`); plugins MAY define others. |
| `step_id` | string | Opaque; echoed in `auth.submit`. |
| `kind` | enum | `phone`, `code`, `password`, `qr`, `email`, `email_code`, `text`, `info`, `done`. |
| `title`, `hint`, `placeholder` | string? | Human text; the core shows them verbatim. |
| `data` | string? | For `qr`: the payload to render as a QR code. |
| `expires_at` | timestamp? | For `qr` and `code`: when the core should ask for a new one (via `auth.begin` again). |
| `can_resend` | boolean | For `code`/`email_code`: the core shows "Resend", which is `auth.begin` with the same method. |
| `min_length`, `max_length` | integer? | Input constraints for `code`/`text`. |
| `error` | string? | The previous `auth.submit` for this flow was rejected; this is why. The step is being asked again. |

Kinds:

- `phone`, `code`, `password`, `email`, `email_code`, `text`: the core collects one
  string and sends `auth.submit`. `password` is masked.
- `qr`: the core renders `data`; there is nothing to submit. The plugin emits the
  next step (or `status: connected`) when the platform confirms the scan, and a new
  `qr` step when the old one expires.
- `info`: a message to show ("Confirm on your phone"); nothing to submit.
- `done`: the flow finished. For `sign_in` the `status` event does the same job,
  but `done` is what closes a `two_factor` flow.

### 7.2 Rules

- A plugin emits at most one *pending* input step per flow at a time. Emitting a new
  step replaces the one on screen.
- `auth.submit` returns `{}` when the value was accepted *for processing*. A wrong
  code is reported by re-emitting the step with `error`, not by failing the request.
  Only transport-level problems fail `auth.submit` (`NETWORK`, `FLOOD_WAIT`,
  `INTERNAL`).
- `auth.cancel` aborts the flow; the plugin returns the account to
  `auth_required` (sign-in) or does nothing further (other flows).
- Calling `auth.begin` while a flow is running restarts the flow. Plugins SHOULD
  reuse what they already know (the phone number) and resend the code.
- A plugin that signs in with nothing but its settings (a bot token) declares
  `auth_methods: ["none"]`, never emits steps, and never reports `auth_required`
  unless the token is rejected.

## 8. Conventions

### 8.1 Ids are opaque strings

Every id (`account_id`, `chat_id`, `message_id`, `user_id`, `topic_id`,
`folder_id`, `sticker_id`, `pack_id`, `session_id`, `poll` option ids, cursors) is a
**non-empty UTF-8 string of at most 256 bytes**. Consumers MUST NOT assume numeric
form, ordering or structure. Uniqueness:

- `chat_id`, `user_id`, `folder_id`, `sticker_id`, `pack_id`, `session_id`: unique
  within an account.
- `message_id`: unique within a chat. The core keys messages by
  `(account_id, chat_id, message_id)`.
- `topic_id`: unique within a chat.

Ids are case-sensitive and compared byte for byte. A plugin MUST emit the same id
for the same object every time (that is what makes re-sync idempotent).

### 8.2 Timestamps

Every timestamp is a string in **RFC 3339 UTC with exactly three fractional digits
and a `Z` suffix**: `2026-10-19T14:03:27.512Z`. Producers MUST emit exactly this
form. Consumers MUST accept any RFC 3339 `date-time` (other offsets, other
precisions) and normalise it to UTC milliseconds. Precision finer than a millisecond
is discarded. There are no unix integers anywhere in the API.

Field names ending in `_at` are timestamps. Durations are integers in seconds
(`duration`, `ttl_seconds`, `*_seconds`) unless the name says otherwise
(`*_ms`).

### 8.3 Text offsets are UTF-16 code units

`Entity.offset` and `Entity.length`, `quote_offset`, and every other position into
message text count **UTF-16 code units**, the way Telegram, JavaScript and Qt do.
An emoji outside the BMP is two units. Plugins written in languages with UTF-8 or
code-point strings (Python, Go, Rust) MUST convert. Offsets are relative to the
message's `text` (or the caption when the text is a caption).

### 8.4 Nullability

- A field that is **absent or `null` means "not reported / unknown"**. The two are
  equivalent everywhere; emitters SHOULD omit rather than write `null`.
- Required fields are listed per DTO. Everything else is optional.
- Booleans the platform cannot tell are left out (unknown), not defaulted to
  `false`. The schema marks each such field as nullable. Where a boolean is
  non-nullable the default is `false`.
- **Folder semantic-null exception (1.3):** `Folder.is_shared` omitted means false,
  while explicitly null means unknown. Preserve that exact value through DTOs,
  method results and events (§9.5); do not apply generic null-as-absent stripping
  to this field.
- **Required-null preview/source exceptions (1.4–1.8):** `members.preview_invite.result`
  and `members.preview_ban.result`
  always include `title`, `user_label` and `kind`, even when null. Omission is
  invalid. `members.preview_admin.result` also requires explicit nullable `title`,
  `user_label`, `kind`, `rights`, `grantable` and `rank`.
  `join_requests.preview_answer.result` requires explicit nullable `title`,
  `user_label`, `kind`, `requested_at` and `about`. Only these annotated fields
  join the Folder exception, including known-type/nested typed wrapper round trips;
  `sources.group_photo.result` additionally requires literal `review_context:null`
  and `bytes_base64:null` for descriptor-only preview responses; final responses
  require both values non-null. These annotations survive nested/repeated typed
  encoding. Other null/merge conventions remain unchanged.
- **Merge-updated DTOs: absent = unchanged.** `Conversation`, `Topic` and `Message`
  are rows the core keeps and that arrive repeatedly (`conversations.upsert`,
  `topics.upsert`, `messages.upsert`, `message.edited`, method results). For them
  every non-required field — scalars included — is nullable on the wire, and an
  absent or `null` field means "leave what you have". A partial update
  `{"id": "c1", "kind": "group", "unread_count": 3}` changes only the unread count.
  The "on create" value in the DTO tables (`archived: false`, `unread_count: 0`,
  `edited: false`, …) is what the core uses when it *creates* the row from an
  update that does not mention the field; it is never implied by a later update.
  To reset a field, send the value explicitly (`"unread_count": 0`). Emitters
  (and SDKs) MUST NOT write such defaults for fields they did not set. Nested value
  objects (`Media`, `Poll`, `Location`, `FolderRules`, …) and non-merged DTOs
  (`Folder`, `Sticker`, `AuthStep`) are replaced wholesale and keep their plain
  defaults. `Draft` is a whole nested snapshot: its absent or null optional
  metadata is unknown in the replacement, not a request to preserve old metadata.
- An **empty array** means "none" (the message has no reactions); an absent array
  means "not reported". In merge-updated rows the core treats an absent array as
  "leave what I have"; this does not merge fields inside a replaced nested value.
- `Conversation.draft`: a `Draft` with empty `text` means "no draft"; absent means
  "the platform did not say". This is how a platform without drafts never wipes a
  draft held locally.
- Strings are never empty where they are required; emit nothing instead of `""`.

### 8.5 Extensions (`ext`)

Every DTO has an optional `ext` object keyed by plugin id:

```json
"ext": {"telegram": {"peer_color": 3, "is_scam": false}}
```

The core stores `ext` verbatim, returns it to the UI untouched, and never
interprets it. Use it for platform-specific facts that have no neutral field. It is
not an excuse to skip neutral fields that exist.

### 8.6 Naming

Fields are `snake_case`. Methods and events are lowercase dotted
`namespace.verb`. Enum values are lowercase `snake_case` strings.

## 9. Data model (DTOs)

Schemas live in `schemas/dto/*.json`; the `$defs` name is the DTO name. Field tables
give `type`, `R` for required, and meaning. `?` after a type marks it nullable.
`ts` is a timestamp (§8.2), `id` an opaque id (§8.1).

### 9.1 `Contact`

A user on the platform as seen by this account.

| field | type | R | meaning |
| --- | --- | --- | --- |
| `id` | id | R | `user_id` |
| `display_name` | string? | | What to show. Plugins SHOULD always fill it. |
| `first_name`, `last_name` | string? | | Where the platform splits names. |
| `username` | string? | | Without the `@`. |
| `phone` | string? | | E.164 where possible (`+4915…`). Used for cross-platform person linking. |
| `avatar_path` | string? | | Local file (§15). |
| `is_bot` | bool? | | |
| `is_contact` | bool? | | In this account's address book. |
| `is_premium`, `is_verified`, `is_deleted` | bool? | | |
| `bio` | string? | | |
| `status` | `OnlineStatus`? | | Snapshot of presence at emit time. |
| `ext` | object | | §8.5 |

### 9.2 `Conversation`

Merge-updated (§8.4): absent = unchanged; "on create" values apply only when the
core first sees the chat.

| field | type | R | meaning |
| --- | --- | --- | --- |
| `id` | id | R | `chat_id` |
| `kind` | `dm` \| `group` \| `channel` | R | |
| `title` | string? | | For a DM the plugin SHOULD fill the peer's display name. |
| `peer_user_id` | id? | | DM only: the other party. |
| `parent_chat_id` | id? | | A channel inside another chat (Discord channels in a server). Forum topics are `Topic`s instead. |
| `username` | string? | | Public handle, if any. |
| `about` | string? | | Description. |
| `archived` | bool? | | on create false |
| `muted` | bool? | | Unknown on platforms without mute. |
| `mute_until` | ts? | | When `muted` ends; absent with `muted: true` means forever. |
| `pinned` | bool? | | |
| `pin_order` | integer? | | Position among pinned chats, 0 = top, when the platform orders them. |
| `folder_ids` | [id] | | Platform folders this chat is in. Absent = not reported. |
| `unread_count` | integer? | | on create 0 |
| `unread_mentions` | integer? | | on create 0 |
| `unread_reactions` | integer? | | on create 0 |
| `marked_unread` | bool? | | The "mark as unread" dot. |
| `read_inbox_max_id` | id? | | Highest incoming message id this account has read, on any device. |
| `read_outbox_max_id` | id? | | Highest outgoing message id the peer has read. |
| `last_message_at` | ts? | | For ordering the chat list before any message is fetched. |
| `is_self_chat` | bool? | | Saved Messages. on create false |
| `avatar_path` | string? | | |
| `member_count` | integer? | | |
| `can_post` | bool? | | False for a broadcast channel you only read. Unknown is treated as true. |
| `is_forum` | bool? | | Has topics (§9.6). |
| `draft` | `Draft`? | | §8.4 for the tri-state rule. |
| `color_index` | integer? | | Peer-chosen palette index for the name/placeholder avatar. |
| `scheduled_count` | integer? | | Messages waiting in the scheduled queue. |
| `auto_delete_seconds` | integer? | | 0 = off. |
| `slow_mode_seconds` | integer? | | |
| `permissions` | object of string → bool? | | Default member permissions, keys as in `group.permissions` (§14.3). |
| `is_verified`, `is_scam`, `is_restricted` | bool? | | |
| `ext` | object | | |

### 9.3 `Message`

Merge-updated (§8.4), including its arrays.

| field | type | R | meaning |
| --- | --- | --- | --- |
| `id` | id | R | |
| `chat_id` | id | R | |
| `topic_id` | id? | | Forum topic. |
| `direction` | `in` \| `out` | R | `out` = sent by this account. |
| `sent_at` | ts | R | For a scheduled message, when it will go out. |
| `sender_id` | id? | | Absent for anonymous channel posts. |
| `sender_name` | string? | | Display name at send time. |
| `sender_title` | string? | | "owner", "admin", or a custom rank, shown beside the name. |
| `text` | string? | | The text, or the caption when `media` is set. Absent for a service message. |
| `entities` | [`Entity`] | | Formatting spans over `text` (§8.3). |
| `media` | `Media`? | | |
| `reply_to` | `ReplyRef`? | | |
| `forward_from` | `ForwardInfo`? | | |
| `grouped_id` | id? | | Album: messages sharing it are drawn as one. |
| `reactions` | [`Reaction`] | | Empty = none. |
| `reactors` | [`Reactor`] | | Newest first, never this account; typically only on live `reaction.changed`. |
| `poll` | `Poll`? | | |
| `location` | `Location`? | | |
| `contact_card` | `ContactCard`? | | |
| `dice` | `Dice`? | | |
| `link_preview` | `LinkPreview`? | | |
| `buttons` | [[`InlineButton`]] | | Rows of a bot's inline keyboard. |
| `views` | integer? | | |
| `replies_count` | integer? | | Comments under a channel post; `replies.list` opens them. |
| `replies_chat_id` | id? | | The discussion chat those comments live in. |
| `effect_id` | id? | | Animation effect attached to the message. |
| `action` | `ServiceAction`? | | Set ⇒ this is a service message. |
| `mentioned` | bool? | | Mentions or replies to this account. |
| `edited` | bool? | | on create false |
| `edited_at` | ts? | | |
| `delivery` | `sending` \| `sent` \| `delivered` \| `read` \| `failed`? | | For `out` messages. |
| `read_by` | [id] | | Per-member read receipts where the platform gives them (WhatsApp). |
| `is_scheduled` | bool? | | on create false; `sent_at` is then the fire time. |
| `is_pinned` | bool? | | |
| `silent` | bool? | | Sent without notification. |
| `ttl_seconds` | integer? | | Self-destruct timer. |
| `via_bot_id` | id? | | |
| `ext` | object | | |

#### `Entity`

| field | type | R | meaning |
| --- | --- | --- | --- |
| `type` | enum | R | `bold`, `italic`, `underline`, `strike`, `spoiler`, `code`, `pre`, `blockquote`, `url`, `text_url`, `mention`, `mention_name`, `hashtag`, `cashtag`, `bot_command`, `email`, `phone`, `custom_emoji`, `bank_card` |
| `offset`, `length` | integer | R | UTF-16 units (§8.3). |
| `url` | string? | | `text_url` |
| `user_id` | id? | | `mention_name` |
| `language` | string? | | `pre` |
| `custom_emoji_id` | id? | | `custom_emoji`; the file comes from `emoji.custom_files`. |
| `collapsed` | bool? | | `blockquote` that starts collapsed. |

Entities MAY overlap and nest. The core renders unknown `type`s as plain text.

#### `Media`

| field | type | R | meaning |
| --- | --- | --- | --- |
| `kind` | enum | R | `photo`, `video`, `gif`, `sticker`, `voice`, `video_note`, `music`, `document`, `other` |
| `mime` | string? | | |
| `bytes` | integer? | | Size. |
| `filename` | string? | | |
| `width`, `height` | integer? | | |
| `duration` | integer? | | Seconds (audio, video). |
| `thumb_path` | string? | | Local thumbnail (§15). |
| `path` | string? | | Local full file, once downloaded. Absent ⇒ `media.download`. |
| `waveform` | [integer] | | Voice: amplitude bars, each 0–31. |
| `title`, `performer` | string? | | Music. |
| `has_spoiler` | bool | | default false |
| `sticker` | `StickerRef`? | | For `kind: sticker`: `{emoji?, pack_id?, format}`. |

#### `ReplyRef`

`{message_id: id (R), chat_id?: id (when the replied-to message is in another
chat), quote_text?: string, quote_entities?: [Entity], quote_offset?: integer,
sender_id?: id, preview?: string}`. `quote_*` is set when the sender quoted part of
the message; `preview` is a short text of the replied message for platforms that
embed it (so the core can render before it has the original).

#### `ForwardInfo`

`{name?: string, sender_id?: id, chat_id?: id, message_id?: id, at?: ts,
signature?: string}`. `name` is what to show when the source cannot be clicked.

#### `Reaction`

`{key: ReactionKey (R), count: integer (R), mine: bool (R), my_count?: integer}`.
`my_count` is for paid reactions (how many this account gave).

#### `ReactionKey`

Exactly one of: `{"emoji": "❤"}`, `{"custom_emoji_id": "…"}`, `{"paid": true}`.

#### `Reactor`

`{user_id: id (R), key: ReactionKey (R), name?: string, at?: ts, unread?: bool}`.

#### `Poll`

`{id?: id, question: string (R), options: [PollOption] (R), total_voters?: integer,
closed: bool, multiple: bool, quiz: bool, anonymous: bool, solution?: string,
solution_entities?: [Entity], close_at?: ts}`; booleans default false.
`PollOption`: `{id: id (R), text: string (R), votes?: integer, chosen?: bool,
correct?: bool}`.

#### `Location`

`{lat: number (R), lon: number (R), title?: string, address?: string, live: bool,
live_until?: ts, heading?: integer, accuracy?: number}`.

#### `ContactCard`

`{name: string (R), phone?: string, user_id?: id, vcard?: string}`.

#### `Dice`

`{emoticon: string (R), value: integer (R)}`; `value` 0 while rolling.

#### `LinkPreview`

`{url?: string, site?: string, title?: string, description?: string,
thumb_path?: string, media?: Media}`.

#### `InlineButton`

`{text: string (R), kind: enum (R), data?: string, url?: string}`; `kind` ∈
`callback`, `url`, `login_url`, `switch_inline`, `web_app`, `buy`, `other`. `data`
is opaque (echoed in `bots.press_button`).

#### `ServiceAction`

| field | type | R | meaning |
| --- | --- | --- | --- |
| `kind` | enum | R | `joined`, `left`, `pinned`, `title_changed`, `photo_changed`, `photo_removed`, `created`, `call`, `ttl_changed`, `topic_created`, `topic_edited`, `history_cleared`, `contact_joined`, `screenshot`, `other` |
| `actor_id` | id? | | Who did it. |
| `target_ids` | [id] | | Who it was done to. |
| `title` | string? | | `title_changed`, `created`, `topic_*` |
| `message_id` | id? | | `pinned` |
| `seconds` | integer? | | `ttl_changed`; `call` duration |
| `video`, `missed` | bool? | | `call` |
| `text` | string? | | `other`: a ready-made line to show. |

### 9.4 `Draft`

`{text: string (R), entities?: [Entity], reply_to?: id, updated_at?: ts}`. Empty
`text` = no draft.

### 9.5 `Folder`

| field | type | R | meaning |
| --- | --- | --- | --- |
| `id` | id | R | |
| `title` | string | R | Literal title; a native default may have no title (`""`). |
| `kind` | custom / default / chatlist | | Omitted ⇒ custom. Unknown values stay unknown. Added in 1.3. |
| `matching` | generic / telegram | | Omitted ⇒ generic. Unknown values stay unknown. Added in 1.3. |
| `emoticon` | string? | | |
| `position` | integer? | | Order in the folder bar. |
| `chat_ids` | [id] | | Explicitly included chats. default `[]` |
| `rules` | `FolderRules`? | | Absent ⇒ the folder is only its list. |
| `is_shared` | bool / null | | Omitted ⇒ false; explicit null ⇒ unknown (1.3). True means joined via a shareable link with read-only rules. |

`FolderRules`: `{include_kinds: [contacts | non_contacts | groups | channels |
bots], exclude_muted: bool, exclude_read: bool, exclude_archived: bool,
exclude_chat_ids: [id], pinned_chat_ids: [id]}`. A chat is in the folder when it is
in `chat_ids` or its kind matches `include_kinds`, and it is not excluded.

The preceding predicate is the existing `matching:generic` rule. For the typed
`telegram` profile, explicit exclusions win, then explicit inclusion/pins; other
chats are unknown when `include_kinds` could select them without proved matching
facts. An empty category list is explicit-only, including a genuinely empty
custom folder; an empty/null rules object never changes its kind to default.
`kind:default` is the native Default0 Inbox routing sentinel, not a custom empty
predicate or a union of root and archived histories. A missing native default
permits a UI-local Inbox fallback, not a fabricated remote Folder0. Archive stays
independently accessible; a custom explicit inclusion may include archived chats.
`kind:chatlist` does not prove joined/read-only or management permission; preserve
unknown share state as null. These fields grant no mutation rights. This version
adds no `Conversation.folder_state`, clock observation or invalidation event.

A producer emitting these native Telegram semantics MUST advertise/enforce both
`folders` and `folders.matching` only when the **actual** `InitializeParams.api_version`
has major1 and minor>=3. Older/invalid cores receive neither gate and direct calls
must refuse before IO. Use the existing initialization field; no new channel or
`ext` semantics. Generic existing plugins/defaults keep major1 compatibility.

### 9.6 `Topic`

Merge-updated (§8.4).

| field | type | R | meaning |
| --- | --- | --- | --- |
| `id` | id | R | |
| `chat_id` | id | R | |
| `title` | string | R | |
| `icon_emoji` | string? | | |
| `icon_custom_emoji_id` | id? | | |
| `icon_color` | integer? | | 24-bit RGB. |
| `is_general` | bool? | | on create false |
| `unread_count`, `unread_mentions`, `unread_reactions` | integer? | | on create 0 |
| `pinned`, `closed`, `hidden` | bool? | | on create false |
| `last_message_at` | ts? | | |
| `last_message_preview` | string? | | |
| `draft` | `Draft`? | | |
| `read_inbox_max_id` | id? | | |

### 9.7 `Profile`

This account's own profile, or another user's full card.

`{user_id: id (R), display_name: string (R), first_name?, last_name?, username?,
phone?, bio?, avatar_path?, birthday?: string ("YYYY-MM-DD" or "--MM-DD" when the
year is hidden), is_blocked?: bool, is_contact?: bool, is_premium?: bool,
common_chats_count?: integer, status?: OnlineStatus, ext?}`.

### 9.8 `Session`

A logged-in device. `{id: id (R), device: string (R), platform: string (R) (OS),
app: string (R), ip?, country?, location?, created_at?: ts, active_at?: ts,
current: bool (R), official?: bool}`. `current` sessions cannot be terminated.

### 9.9 `Sticker`, `StickerPack`, `Gif`

`Sticker`: `{id: id (R), pack_id?: id, emoji?: string, format: static | animated |
video (R), thumb_path?, path?, width?, height?, premium: bool}`. `animated` is
Lottie (`.tgs` or `.json`), `video` is WebM/VP9 with alpha. `thumb_path` is filled
lazily by `stickers.thumb`.

`StickerPack`: `{id: id (R), title: string (R), short_name?, count: integer,
kind: stickers | emoji (R), installed?: bool, thumb_path?}`.

`Gif`: `{id: id (R), thumb_path?, path?, width?, height?, duration?: integer,
mime?: string}`.

### 9.10 `Story`

`{id: id (R), user_id: id (R), media: Media (R), caption?: string, entities?,
posted_at?: ts, expires_at?: ts}`.

### 9.11 `Member`

`{user: Contact (R), role: owner | admin | member | restricted | banned | left (R),
rank?: string, joined_at?: ts, invited_by?: id}`.

### 9.12 `OnlineStatus` and `PresenceAction`

`OnlineStatus`: `{state: online | offline | recently | within_week | within_month |
long_ago | hidden (R), last_seen_at?: ts, until?: ts}`. `until` for `online`: when
the platform will flip it to offline without news.

`PresenceAction` (what someone is doing in a chat): `typing`, `recording_voice`,
`recording_video`, `uploading`, `choosing_sticker`, `playing`, `speaking`,
`cancel`. `cancel` clears whatever was showing.

### 9.13 `PrivacyRule`

`{key: string (R), label: string (R), value: everybody | contacts | nobody (R),
choices: [everybody | contacts | nobody] (R)}`. Keys are plugin-defined
(`last_seen`, `phone`, `photo`, …); `label` is what the UI shows.

### 9.14 `AuthStep`

See §7.1.

## 10. Events (plugin → core)

Notifications; the method name is the event name. Every event's params carry
`account_id`. Schemas: `schemas/events.json#/$defs/<event>`.

Any event MAY be sent as a *request* (with an `id`) instead of a notification; the
core then answers `{}` once the event has been ingested. Use that for bulk pushes
(§16).

| event | params (besides `account_id`) | when |
| --- | --- | --- |
| `status` | `state` (§4.4), `detail?: string`, `reconnecting: bool`, `me?: Contact` | On every state change, and when `me` becomes known. |
| `conversations.upsert` | `conversations: [Conversation]` | Chats discovered or changed (title, unread, pin, …). Partial updates are the norm: emit the fields you know; absent = unchanged (§8.4). |
| `conversations.synced` | `chat_ids: [id]` | After a **complete** chat-list sync: every chat the account currently has. The core hides chats not listed (left groups). Never send a partial list here. |
| `messages.upsert` | `messages: [Message]` | New or re-fetched messages. Idempotent by `(chat_id, id)`; an existing row is merged field by field (§8.4). |
| `messages.deleted` | `chat_id?: id`, `message_ids: [id]` | Some platforms report deletions without the chat (Telegram private chats); then omit `chat_id` and the core matches by id across DMs. |
| `message.edited` | `message: Message` | The message changed (text, media, pin…). The core snapshots the previous version when `text`, `entities` or `media` actually differ from what it holds, then merges (§8.4). |
| `reaction.changed` | `chat_id`, `message_id`, `reactions: [Reaction]`, `reactors?: [Reactor]` | Someone reacted or un-reacted, live. The full current reaction list. |
| `contacts.upsert` | `contacts: [Contact]` | |
| `folders.synced` | `folders: [Folder]` | The **whole** folder set; the core deletes folders not listed. |
| `topics.upsert` | `chat_id`, `topics: [Topic]`, `complete: bool` | `complete: true` ⇒ this is every topic of the chat (the core hides the rest). Topics are merged field by field (§8.4). |
| `read.outbox` | `chat_id`, `topic_id?`, `max_message_id` | The peer read this account's messages up to here. |
| `read.inbox` | `chat_id`, `topic_id?`, `max_message_id`, `unread_count?: integer` | This account read up to here on another device. |
| `presence` | `user_id`, `chat_id?`, `topic_id?`, `online?: OnlineStatus`, `action?: PresenceAction`, `expires_at?: ts` | At least one of `online` and `action`. `chat_id` names the group the action happens in; absent for a DM or a plain online change. Actions expire after `expires_at` or 6 s. |
| `draft.changed` | `chat_id`, `topic_id?`, `draft: Draft` | Draft changed on another device. Empty text = cleared. |
| `avatar.ready` | `kind: user \| chat`, `id`, `path` | An avatar file is on disk. |
| `media.ready` | `chat_id`, `message_id`, `thumb_path?`, `path?` | A thumbnail or full file for a message is on disk (auto-download, or a download the plugin finished on its own). |
| `transfer.progress` | `request_id?: number \| string`, `direction: download \| upload`, `chat_id?`, `message_id?`, `done_bytes`, `total_bytes?` | Progress of a transfer. `request_id` is the id of the core request that caused it (`media.download`, `messages.send_file`, …). |
| `auth.step` | `step: AuthStep` (§7.1) | |

A plugin SHOULD emit events only for started accounts and MUST stop emitting for an
account once `account.stop` has returned.

### 10.1 Echoes of core-initiated changes

For dialog preference controls, the empty `chats.set_flags` result contains no
observed flag values. Apply a sparse platform observation from an acknowledged
`conversations.upsert` or an explicit `chats.get` read. Preserve unknown fields
and require fresh evidence after an ambiguous setter outcome.

When the core changes something through a request with a locally applicable result (`messages.pin`, `read.send_receipt`, `drafts.save`, `messages.edit`, `messages.send`,
`reactions.set`, …) and the request succeeds, **the core applies the result itself**:
it owns the state and does not wait for an event. Most platforms then push the same
change back as an update; the plugin MAY forward it as the matching event and SHOULD
NOT try to suppress it. The core is idempotent for these echoes: a `messages.upsert`
or `message.edited` whose content equals what it holds changes nothing and creates
no edit version; a `conversations.upsert` with the same flags is a no-op; a
`draft.changed` older than the stored draft (by `updated_at`) is ignored.
For a whole `Draft` snapshot, compare `text`, `entities`, `reply_to` and `ext`:
equal content emits no change, but a newer explicit `updated_at` still advances
the stored freshness watermark. An identical undated snapshot is a no-op. A plugin
MUST NOT echo *more* than the platform reports (no synthetic events "to be safe").

## 11. Requests (core → plugin)

Every method lists its params (always including `account_id` unless process-scoped),
its result, the capability that gates it (§14) or `required`, and the errors it
typically returns besides the universal ones (`INVALID_PARAMS`, `UNKNOWN_ACCOUNT`,
`AUTH_REQUIRED`, `NETWORK`, `FLOOD_WAIT`, `INTERNAL`, `CANCELLED`). Schemas:
`schemas/methods/<area>.json#/$defs/<method>.params` and `….result`. The
machine-readable list of methods and their capability is exported by `ch-protocol`
(`METHODS`) and by `schemas/methods/registry.json`.

Common parameter conventions:

- `reply_to?: ReplyTarget` on sending methods: `{message_id: id (R), quote_text?:
  string, quote_offset?: integer}` (quote fields need `quote_reply`).
- `topic_id?` on sending methods routes into a forum topic.
- `silent?: bool` (`send.silent`), `schedule_at?: ts` (`send.schedule`).
- Paged lists take `limit: integer` and `cursor?: string`, and return `next_cursor?:
  string` (absent = no more). Cursors are opaque and plugin-defined; a plugin that
  pages by id puts the id in the cursor, one that pages by time puts a time in it.
- Methods that change a message return the fresh `Message` when the platform echoes
  it, so the core can ingest it without another fetch; `message` is nullable where
  the platform does not.

### 11.0 `$/cancelRequest` (both directions, notification)

`{"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": 42}}`

Asks the receiver to stop working on request `id`. The receiver SHOULD stop as
soon as practical and MUST still send a response for `id`: either the normal result
if it had already finished, or an error with `CANCELLED` (-32800). A cancel for an
unknown or already-answered id is ignored. This is the one cancellation mechanism;
there is no per-method cancel. Transfers are cancelled by cancelling the request
that started them.

### 11.1 Lifecycle (`required`)

**`initialize`** (process-scoped)
- params: `api_version: string` (the core's), `core_version: string`,
  `plugin_dir: string`, `locale: string` (BCP 47, e.g. `ru-RU`), `log_level: string`.
- result: `api_version: string` (the plugin's), `capabilities: Capabilities`
  (§14), `plugin_version?: string`.

**`shutdown`** (process-scoped) — params: none. result: `{}`.

**`ping`** (process-scoped) — params: none. result: `{busy?: bool}`.

**`account.start`**
- params: `account_id`, `settings: object` (the `settings_schema` values with
  secrets merged in), `secrets: object of string → string` (from `secrets.set`),
  `state_dir: string` (private, persistent, never touched by the core),
  `cache_dir: string` (for media; the core may purge it, §15), `ghost: bool`
  (§17), `auto_download: {photos: bool, videos_max_bytes: integer, files_max_bytes:
  integer, voice: bool}` (what the plugin may fetch without being asked; 0 = never).
- result: `{}`.
- errors: `INVALID_PARAMS` when settings are unusable (the message is shown to the
  user), `INTERNAL`.

**`account.stop`** — params: `account_id`. result: `{}`.

### 11.2 Auth (`auth.interactive`)

**`auth.begin`** — params: `account_id`, `method: string` (one of the manifest's
`auth_methods`). result: `{}`. The plugin then emits `auth.step`.

**`auth.submit`** — params: `account_id`, `flow: string`, `step_id: string`,
`value: string`. result: `{}`. §7.2 for the acceptance rule.

**`auth.cancel`** — params: `account_id`, `flow: string`. result: `{}`.

### 11.3 Messages

**`messages.fetch_recent`** (`required`) — the one history method every plugin has.
- params: `account_id`, `chat_id`, `topic_id?`, `limit: integer (1–200)`,
  `cursor?: string` (absent = newest page).
- result: `messages: [Message]` (newest first), `next_cursor?: string` (for the
  page *older* than this one).
- errors: `NOT_FOUND` (no such chat), `FORBIDDEN`.
- The core also ingests the returned messages, so the plugin need not emit them
  as `messages.upsert` too.

**`messages.get`** (`messages.get`) — params: `account_id`, `chat_id`,
`message_id`. result: `message: Message?` (absent = gone).

**`messages.send`** (`required`)
- params: `account_id`, `chat_id`, `text: string`, `entities?: [Entity]`
  (`send.entities`), `reply_to?: ReplyTarget`, `topic_id?`, `comment_to?: id`
  (`comments.send`: post as a comment under channel post `comment_to`; the result
  then belongs to the discussion chat), `comment_review?: CommentReview`,
  `silent?`, `schedule_at?`, `no_webpage?: bool`
  (`send.no_webpage`), `effect_id?: id` (`send.effects`), `client_id?: string` (an
  id the plugin MAY echo in `Message.ext` for de-duplication; optional).
- result: `message: Message`.
- errors: `FORBIDDEN` (cannot post here), `NOT_FOUND`, `NOT_SUPPORTED` (an option
  whose capability is missing was set).

`CommentReview` contains exactly `thread_chat_id: id` and `root_message_id: id`.
It requires a non-null `comment_to`. For this form, the plugin must resolve the
original channel post and confirm that both discussion IDs still match before
the send. An absent `comment_review` retains the ordinary send contract.

**`messages.send_file`** (`send.file`)
- params: `account_id`, `chat_id`, `path: string` (absolute, readable by the
  plugin), `caption?: string`, `entities?`, `reply_to?`, `topic_id?`, `as_file?: bool`
  (`send.as_file`: skip compression), `spoiler?: bool` (`send.spoiler`), `kind?:
  auto | voice | video_note | photo | video | document` (`voice` needs `send.voice`,
  `video_note` needs `send.video_note`), `silent?`, `schedule_at?`, `ttl_seconds?`
  (`send.ttl`), `mime?: string`, `filename?: string`, `duration?: integer`,
  `waveform?: [integer]`.
- result: `message: Message`.
- Progress via `transfer.progress` with this request's id; cancellable.

With `send.schedule_file: true`, a supplied `schedule_at` is a concrete future
time for one ordinary attachment. The acknowledged outgoing `Message` has the
exact original chat and topic, `is_scheduled: true`, `sent_at` equal to the
requested time and a positive ID from the native scheduled queue. A scheduled
receipt never creates an ordinary History row or delivery echo. The existing
`send.file.source_release` promise still governs source ownership. If the
native acknowledgement cannot be proved, retain an unknown outcome without
replay. A supported date is at least 60 seconds ahead at dispatch and excludes
the online-only sentinel. Ordinary immediate file sends keep their existing
behavior. Album scheduling is a separate operation.

**`messages.send_album`** (`send.album`)
- params: `account_id`, `chat_id`, `items: [{path, caption?, entities?, spoiler?,
  as_file?, kind?, filename?}]` (2 to `send.album.max`), `caption?: string` (album caption),
  `entities?`, `reply_to?`, `topic_id?`, `silent?`, `schedule_at?`.
- result: `messages: [Message]` (one per item, or one for all, as the platform does).
  For `send.album.layout: "grouped_messages"`, Telegram returns each confirmed
  outgoing message in submission order, with the same nonzero `grouped_id`.
  The desktop sends a photo and MP4 video selection as one album, including
  within a forum topic. Metadata for video items comes from the staged file.

With `send.schedule_album: true`, a supplied `schedule_at` selects one
explicit future delivery for the group. The result has one distinct outgoing
scheduled ID for every input in the exact original order, a shared nonzero
group ID, and the original chat, topic, reply and planned time. The queue
receipt does not enter ordinary History. A lost or ambiguous receipt remains
unknown without another send. Telegram ordinary and silent album sends keep
their existing behavior. MAX uses `"single_message"` with every attachment on
one message.

**`messages.edit`** (`edit`) — params: `account_id`, `chat_id`, `message_id`,
`text?: string`, `entities?`, `path?: string` (`edit.media`: replace the media),
`no_webpage?: bool`. `text` on a media message edits the caption (`edit.caption`).
result: `message: Message`. errors: `FORBIDDEN` (too old, not mine).

**`messages.delete`** (`delete`) — params: `account_id`, `chat_id`, `message_ids:
[id]`, `revoke: bool` (true = for everyone; false needs `delete.for_me`).
result: `{}`.

**`messages.forward`** (`forward`) — params: `account_id`, `from_chat_id`,
`message_ids: [id]`, `to_chat_id`, `topic_id?`, `drop_author?: bool`
(`forward.drop_author`), `drop_captions?: bool`, `silent?`, `schedule_at?`.
result: `messages: [Message]`.

**`messages.pin`** (`pin`) — params: `account_id`, `chat_id`, `message_id`,
`silent?: bool`, `for_me_only?: bool`. result: `{}`.

**`messages.unpin`** (`unpin`) — params: `account_id`, `chat_id`, `message_id?`
(absent = unpin all). result: `{}`.

**`messages.seen_by`** (`seen_by`) — params: `account_id`, `chat_id`,
`message_id`. result: `users: [{user_id, name?, at?}]`.

**`messages.translate`** (`translate`) — params: `account_id`, `chat_id`,
`message_id`, `to_language: string` (BCP 47). result: `text: string`,
`entities?`, `from_language?: string`.

**`messages.transcribe`** (`transcribe`) — params: `account_id`, `chat_id`,
`message_id`. result: `text: string`, `pending: bool` (true = still being worked
on; call again later). errors: `FORBIDDEN` (needs a paid tier).

### 11.4 History

**`history.around`** (`history.jump_to_date`) — params: `account_id`, `chat_id`,
`topic_id?`, `at: ts`, `limit`. result: `messages: [Message]` (newest first, the
page containing or nearest to `at`), `older_cursor?`, `newer_cursor?` (for
`messages.fetch_recent` and `history.fill_gap` respectively).

**`history.sample_before`** (`history.sample_before`, since 1.18) takes
`account_id`, `chat_id`, an exclusive `before_at` timestamp and a limit of 1–100.
The reply contains only `messages`. The client can show these rows separately
from saved history. A sample may be incomplete, and carries no cursor, gap,
navigation or action authority.
Contact Hub also uses this method for MAX scrollback when a saved window runs
out or crosses a known hole. It may add validated, previously unseen messages
under its original connected-account and local history scope. A sample never
sets the conversation's start, advances a durable cursor, or closes a gap.
An empty result stops the current scrollback without certifying completeness.

**`history.fill_gap`** (`history.fill_gap`) — messages *newer* than a known point.
params: `account_id`, `chat_id`, `topic_id?`, `after_message_id: id`,
`before_message_id?: id`, `limit`, `cursor?` (the `next_cursor` of the previous
page; absent = start right after `after_message_id`). result: `messages: [Message]`
(oldest first), `next_cursor?` (more in the same direction). The core uses it to close holes left by
missed live updates; a plugin that cannot page forwards omits the capability and the
core falls back to `messages.fetch_recent` paging.

There is deliberately no `messages.search`: the core indexes locally (full-text)
everything it has ingested and searches that, so results are instant and identical
across platforms; `media.search` (§11.5) is the one platform-side search. A later
minor version may add platform search for history the core has not fetched.

### 11.5 Media

**`media.download`** (`media.download`) — params: `account_id`, `chat_id`,
`message_id`, `what: full | thumb`, `priority?: integer`. result: `path: string`,
`mime?`, `bytes?`. Progress via `transfer.progress`; cancellable (§11.0). errors:
`NOT_FOUND` (media gone), `FLOOD_WAIT`.

With API 1.18 and `media.attachments`, a MAX album has an ordered
`ext.max.attachments` list of two to ten `{id, media}` entries. The selector
combines the media kind and canonical native ID. The entry carries media
metadata only. The caller passes `attachment_id` with the original account,
chat and message IDs. The plugin checks membership on a fresh native read and
echoes that selector in the result. Single-attachment calls omit the selector
on both sides. The plugin uses `ext.max.attachment_count` when only the count
of a multi-attachment message is supported.

A positive `max_bytes` requires `media.download_bounded: true` and
`what: "full"`. Values are at most 2,147,483,648 bytes. The plugin checks a
known positive size for the selected attachment against the limit before
starting its byte transfer, then enforces the limit throughout the transfer.
A size refusal must leave no published cache file or ready event. An absent
or null maximum retains the ordinary acquisition behavior.

With `media.download_bounded_http: true`, a bundled MAX connector can apply
the same hard limit to the exact original photo, video, audio or selected
album member when its metadata has no size. The complete HTTPS response must
declare one positive `Content-Length` within the limit. The result gives the
actual byte count, and a count mismatch or incomplete object cannot publish a
cache file. A bounded album member also requires `media.attachments`.

**`media.search`** (`media.search`) — params: `account_id`, `chat_id`, `topic_id?`,
`kind: photo | video | music | voice | document | link | gif | round`, `query?:
string`, `limit`, `cursor?`. result: `messages: [Message]`, `next_cursor?`.

**`avatars.download`** (`avatars`) — params: `account_id`, `kind: user | chat`,
`id`, `size?: small | big`. result: `path?: string` (absent = no avatar).

### 11.6 Reactions

**`reactions.available`** (`reactions.set`) — params: `account_id`, `chat_id?`.
result: `reactions?: [ReactionKey]` (absent = any emoji is allowed; `[]` = none
allowed), `allow_custom: bool`, `max_per_message?: integer`.

**`reactions.set`** (`reactions.set`) — params: `account_id`, `chat_id`,
`message_id`, `reactions: [ReactionKey]` (the full new set of this account's
reactions; `[]` clears), `big?: bool`. result: `message?: Message`.

**`reactions.paid`** (`paid.react`) — params: `account_id`, `chat_id`,
`message_id`, `count: integer ≥ 1`, `anonymous?: bool`. result: `message?: Message`.
errors: `FORBIDDEN` (not enabled here, or insufficient balance).

**`reactions.paid_balance`** (`paid.react`) — params: `account_id`. result:
`balance?: integer`, `currency?: string`.

**`reactions.who`** (`reactions.who`) — params: `account_id`, `chat_id`,
`message_id`, `key?: ReactionKey`, `limit`, `cursor?`. result: `reactors:
[Reactor]`, `next_cursor?`.

**`reactions.effect`** (`reactions.effects`) — params: `account_id`, `key:
ReactionKey`. result: `path?: string` (a Lottie or video to play around the
reaction; absent = none).

**`reactions.list_unread`** (`reactions.unread`) — params: `account_id`, `chat_id`,
`topic_id?`, `limit`. result: `message_ids: [id]` (oldest first).

**`reactions.read`** (`reactions.unread`) — params: `account_id`, `chat_id`,
`topic_id?`. result: `{}`.

### 11.7 Polls

**`polls.create`** (`polls.create`) — params: `account_id`, `chat_id`, `question:
string`, `options: [string]` (2..`max_options`), `multiple?: bool`, `quiz?: bool`,
`anonymous?: bool` (default true), `correct_option?: integer` (quiz; index into
`options`), `solution?: string`, `solution_entities?`, `close_after_seconds?:
integer`, `reply_to?`, `topic_id?`, `silent?`, `schedule_at?`. result: `message:
Message`.

**`polls.vote`** (`polls.vote`) — params: `account_id`, `chat_id`, `message_id`,
`option_ids: [id]` (`[]` retracts). result: `message?: Message`.

**`polls.close`** (`polls.close`) — params: `account_id`, `chat_id`,
`message_id`. result: `message?: Message`.

### 11.8 Bots

**`bots.commands`** (`bots.commands`) — params: `account_id`, `bot_id`, `chat_id?`.
result: `commands: [{command: string, description: string}]`.

**`bots.press_button`** (`bots.buttons`) — params: `account_id`, `chat_id`,
`message_id`, `button: InlineButton`, `row: integer`, `column: integer`. result:
`text?: string` (a toast to show), `url?: string` (to open), `message?: Message`
(the message if the bot edited it).

### 11.9 Read state and typing

**`read.send_receipt`** (`read_receipts`) — params: `account_id`, `chat_id`,
`topic_id?`, `max_message_id`. result: `{}`. Never called while ghost mode is on.

**`typing.send`** (`typing`) — params: `account_id`, `chat_id`, `topic_id?`,
`action: PresenceAction`. result: `{}`. The core repeats it every 5 s while the
user types and sends `cancel` when they stop. Never called while ghost mode is on.

**`mentions.list_unread`** (`mentions.unread`) — params: `account_id`, `chat_id`,
`topic_id?`, `limit`. result: `message_ids: [id]` (oldest first).

**`mentions.read`** (`mentions.unread`) — params: `account_id`, `chat_id`,
`topic_id?`. result: `{}`.

### 11.10 Pins

**`pins.list`** (`pins.list`) — params: `account_id`, `chat_id`, `topic_id?`,
`limit`, `cursor?`. result: `messages: [Message]` (newest first), `next_cursor?`.

### 11.11 Drafts

**`drafts.save`** (`drafts.sync`) — params: `account_id`, `chat_id`, `topic_id?`,
`draft: Draft` (empty text clears). result: `{}`.

### 11.12 Scheduled messages

**`scheduled.list`** (`scheduled`) — params: `account_id`, `chat_id`. result:
`messages: [Message]` (soonest first, `is_scheduled: true`).

**`scheduled.edit`** (`scheduled.edit`) — params: `account_id`, `chat_id`,
`message_id`, `text?`, `entities?`, `schedule_at?: ts` (absent keeps the time).
result: `message?: Message`.

**`scheduled.delete`** (`scheduled`) — params: `account_id`, `chat_id`,
`message_ids: [id]`. result: `{}`.

**`scheduled.send_now`** (`scheduled`) — params: `account_id`, `chat_id`,
`message_ids: [id]`. result: `{}`.

### 11.13 Threads and comments

**`replies.list`** (`replies.list`) — params: `account_id`, `chat_id`,
`message_id`, `limit`, `cursor?`. result: `messages: [Message]` (newest first;
their `chat_id` is the discussion chat's), `thread_chat_id?: id`,
`thread_root_message_id?: id`, `next_cursor?`. A plugin that can verify reviewed
comments returns the original discussion message ID in `thread_root_message_id`
alongside the non-null `thread_chat_id`. A core must obtain this pair from the
same live plugin run before using `comment_review`. An absent root leaves the
result usable for reading. The two new optional reviewed members are omitted
when unavailable and reject explicit nulls when sent.

### 11.14 Forum topics

**`topics.list`** (`topics`) — params: `account_id`, `chat_id`, `limit?`, `cursor?`.
result: `topics: [Topic]`, `next_cursor?`.

**`topics.create`** (`topics.manage`) — params: `account_id`, `chat_id`, `title`,
`icon_color?: integer`, `icon_custom_emoji_id?: id`. result: `topic: Topic`.

**`topics.edit`** (`topics.manage`) — params: `account_id`, `chat_id`, `topic_id`,
`title?`, `closed?: bool`, `hidden?: bool`, `icon_custom_emoji_id?`. result: `{}`.

**`topics.pin`** (`topics.pin`) — params: `account_id`, `chat_id`, `topic_id`,
`pinned: bool`. result: `{}`.

### 11.15 Chats

**`chats.get`** (`chat.get`, added in 1.1.0) takes `account_id` and `chat_id`.
Read exactly one whole chat in the specified account and return
`{ "conversation": Conversation }` with the requested ID, actual kind and freshly
observed fields. An absent or null optional flag is unknown in this observation.
An explicit false clears a previously stored true under the usual sparse merge.
Return `NOT_FOUND` for a definitively missing chat. Other failures retain their
ordinary errors. A failed or mismatched read leaves stored rows intact. This read
requires no companion event and must never emit `conversations.synced`.

**`chats.sync`** (`chat.sync`) — params: `account_id`, `include_archived?: bool`
(default true). result: `{}`. The plugin re-emits `conversations.upsert` for every
chat and finishes with `conversations.synced`. (Plugins also do this unprompted
after connecting.)

**`chats.set_flags`** (`chat.flags`) — params: `account_id`, `chat_id`, `pinned?:
bool` (`chat.pin`), `muted?: bool` (`chat.mute`), `mute_until?: ts` (with `muted:
true`; absent = forever), `archived?: bool` (`chat.archive`), `marked_unread?: bool`
(`chat.mark_unread`). Only present fields are changed. result: `{}`. A present field
whose capability is missing ⇒ `NOT_SUPPORTED`, nothing changed.

**`chats.clear_history`** (`chat.clear`) — params: `account_id`, `chat_id`,
`revoke?: bool` (for everyone), `topic_id?`. result: `{}`.

**`chats.leave`** (`chat.leave`) — params: `account_id`, `chat_id`, `delete?: bool`
(also delete the conversation locally on the platform). result: `{}`.

#### API1.13 reviewed original leave subset

The broad optional/null `delete` parameter above is unchanged. This optional
profile accepts only explicit false and only original human self leave from a
supported ordinary joined basic group, supergroup or broadcast. No implicit
DeleteHistory, peer deletion, kick, redirect, retry or rejoin is permitted.

Original closed getter params are exactly `{account_id,chat_id}`. Optional
`conversation.ext.telegram.chat_leave` has EXACTLY six required fields:
`{version:1,can_leave:boolean,kind,peer_label,proof_id,read_id}`. With true, kind
is basicGroup/supergroup/broadcast, peer_label is safe nonblank literal text<=32KiB
matching the ordinary title, proof_id is opaque64 lowercase hex and read_id is
the original positive signed64 JSON-RPC ID. With false, those four fields are
explicit null. Absence means unsupported. Ordinary Conversation omission/null
semantics remain unchanged. Marked group/channel syntax and ordinary kind/title
agreement are checked; actual exact original peer/self/membership authority must
be retained independently by runtime consumers.

Reviewed final params are closed and required:
`{account_id,chat_id,delete:false,review:{proof_id,read_id}}`.
The only reviewed success is closed
`{chat_leave:{version:1,proof_id,read_id}}` with the exact consumed tuple. Bare
Empty, matching updates or a later membership read cannot provide this ACK.
All raw duplicates (including escaped aliases), extras, missing fields, coercions
and bool/float IDs are refused before generic DTO/Value projection. Reviewed
bodies<=128KiB and frames<=132KiB; original whitespace counts toward the cap.
There is no new error detail: possible-write error/loss remains unknown and
nonretryable unless a runtime can establish no dispatch before publication.
Only genuine original sender/result/drain evidence may release actual work.

Serializing these types, matching tuple scalars or observing a current peer
never supplies original read/run/handler authority, human consent, consumed proof,
pinned transport correlation or completion. Explicit UI review, original owner
retention, combined budgets and actual sender drain remain runtime requirements.
This subset does not delete local history/files or optimistically remove a chat.

**`chats.set_auto_delete`** (`auto_delete`) — params: `account_id`, `chat_id`,
`seconds: integer` (0 = off). result: `{}`.

**`chats.reorder_pinned`** (`chat.reorder_pinned`) — params: `account_id`,
`chat_ids: [id]` (top first), `folder_id?`. result: `{}`. This broad legacy method
keeps its open params, unconstrained old arrays, optional/null/string folder IDs,
60s timeout and default empty result. Optional `review`/`pinned_order` fields are
additive; absent/null optional ACKs remain empty-compatible. Every non-null ACK
must validate before generic DTO/Empty projection, including original duplicate
protection. Presence of `review`, including null, selects strict reviewed syntax.

**`chats.preview_pinned_order`** (`chat.reorder_pinned.preview`) — read-only,
60s. Exact closed params `{account_id,folder_id:null}`; every field required.
No omitted/0/"0"/archive/custom-folder selector, aliases, extras or duplicate keys.
Exact closed result:

```json
{"version":1,"can_reorder":true,"items":[{"chat_id":"7","label":"Human","kind":"user"},{"chat_id":"-8","label":"Group","kind":"basicGroup"}],"proof_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","read_id":41}
```

This is synthetic syntax, never a proof issued by an account. `PinnedItem` has
exactly `chat_id,label,kind`; kind is `user|bot|savedMessages|basicGroup|supergroup|broadcast`.
Actionable results contain the complete unique top-first roster of2..64 canonical
marked peer IDs, an opaque64-lowercase-hex original proof and the exact positive
signed64 original read RPC ID. Unavailable is exactly
`{version:1,can_reorder:false,items:[],proof_id:null,read_id:null}`; it makes no
zero-pins claim. Never truncate an unsupported/incomplete/overbound roster.

Reviewed support requires original initialize and plugin/manifest API major1,
minor>=14, literal `chat.reorder_pinned.preview:true`, exact closed
`chat.reorder_pinned:{review_profile:1,folder:"inbox",force:false}` and both
registered original preview/setter handlers with raw validation, receive and
publication seams. Strict integer1/literal false; a broad boolean setter
capability grants no reviewed support. Closed declarations are support facts,
never human consent or original owner authority.

Reviewed final params are exactly
`{account_id,chat_ids:[Id...],folder_id:null,review:{proof_id,read_id}}`, with every
field required. Native/Host must prove a changed exact full permutation of that
original roster; syntax validation checks canonical IDs, uniqueness and bounds
without manufacturing original ownership. No add/omit/no-op/force/topic/target
or replacement scope. Only the exact original final can return
`{pinned_order:{version:1,proof_id,read_id}}`, matching the consumed original tuple.
Bare `{}`, null/default ACK, duplicate/escaped alias or mismatching original read
ID refuses reviewed success before generic projection. SDK response helpers also
check the real positive signed64 final RPC ID.

Preview/final bodies<=128KiB, frames<=132KiB and each safe Unicode label<=32KiB
UTF-8; original whitespace/escapes count. Required nullable fields are serialized.
Original run/account/complete read, sealed proof consumption, preflight, raw
InputDialogPeer-wrapped peers, force-absent mutation and exact original4-byte
BoolTrue receive/drain remain runtime requirements. There is no new error detail.
Another client can change the list after preflight; Telegram offers no CAS.
The SDK never sorts the cached chat list, persists a pin rank or heals unknown
attempts through a later read.

### 11.16 Folders

**`folders.list`** (`folders`) — params: `account_id`. result: `folders: [Folder]`.

**`folders.create`** (`folders.manage`) — params: `account_id`, `title`,
`emoticon?`, `chat_ids: [id]`, `rules?: FolderRules`. result: `folder: Folder`.

**`folders.rename`** (`folders.manage`) — params: `account_id`, `folder_id`,
`title?`, `emoticon?`. result: `{}`.

**`folders.delete`** (`folders.manage`) — params: `account_id`, `folder_id`.
result: `{}`.

**`folders.set_chats`** (`folders.edit`) — params: `account_id`, `folder_id`, `add:
[id]`, `remove: [id]`. result: `{}`.

**`folders.set_rules`** (`folders.rules`) — params: `account_id`, `folder_id`,
`rules: FolderRules`. result: `{}`. errors: `FORBIDDEN` for a shared folder.

**`folders.preview_rules`** (`folders.rules.preview`, API1.15) — read-only,
timeout60s, progress=false. Exact params `{account_id,folder_id}` select an existing
ordinary Telegram custom folder. `folder_id` is a canonical decimal string for
signed int32>=2 (maximum2147483647), never a numeric value, alias, leading-zero,
Inbox/Archive/All or omitted/null selector. Syntax selects; it grants no authority.

The closed result has all five fields required:
`{version:1,can_edit,folder,proof_id,read_id}`. `can_edit:false` requires the other
three values literally null, with no rules/count/cache claim. A supported result
requires full non-null
`folder:{folder_id,title,rules,reference_counts}`, a64-lowercase-hex proof and the
original positive signed64 read request ID. Returned folder/read IDs match the
original request. Missing targets are NotFound, not fabricated unsupported empties.
`title` is nonblank safe literal Unicode<=4KiB UTF-8. All nested fields are required
and closed. `reference_counts:{included,pinned,excluded}` contains strict
integers0..4096 for the exact original include_peers/pinned_peers/exclude_peers
vector sizes. These read-only original facts are sealed with the proof; they are
not dynamic membership totals, cached counts or renderer-submitted overrides.

`EditableRules` has exactly `include_kinds`, `exclude_muted`, `exclude_read`,
`exclude_archived`. The category array is a unique canonical subset in order
contacts, non_contacts, groups, channels, bots. `channels` is the frozen DTO name
for native broadcasts. The three exclusions require literal booleans. Empty
categories are supported only with original explicit included/pinned references;
excluded-only references do not rescue an empty include expression. The all-five,
only-exclude_archived expression with all three counts0 is unsupported; an
original explicit exclusion prevents that main-list equivalence. Native/Host
independently establish original facts and compare the complete native definition.

Reviewed support requires original negotiated initialize/plugin API major1/minor>=15,
`folders`+`folders.matching`, literal `folders.rules.preview:true`, exact closed
`folders.rules:{review_profile:1,fields:["include_kinds","exclude_muted","exclude_read","exclude_archived"]}`,
and both original registered methods. Actual SDK paths enforce this profile;
older/incomplete declarations never select a permissive generic fallback for a
reviewed call. Generic boolean/object capability semantics elsewhere stay frozen.

The reviewed setter's raw params are exactly
`{account_id,folder_id,rules:RuleChanges,review:{proof_id,read_id}}`. `RuleChanges`
has1..4 supplied keys from the four editable fields, with no null/default insertion
or explicit peer/pin arrays. Each supplied field must differ from the sealed
original; unmentioned fields preserve it. Native/Host compare the original and
proposed full expression independently. The final accepts no reference counts,
target override, native definition or cached roster. Its result is exactly
`{folder_rules:{version:1,proof_id,read_id}}`, matching the original consumed review
tuple and final request. Missing, null or bare `{}` cannot acknowledge a reviewed
final. Original duplicates, including escaped aliases and duplicate method/params
ancestors, fail before Value/dictionary/DTO collapse. Required nullable preview
fields survive Rust serde and Python typed wrappers/repeated encoding.

Without a review, open FolderRules/params, omitted/default/nullable legacy members,
optional peer arrays, default Empty, absent ACK and optional-null ACK behavior
remain frozen. A present non-null optional `folder_rules` extension must validate
before generic projection, including original duplicate protection. New serializable
DTOs and declaration helpers provide syntax/scalar correlation only. Original
identity, complete native snapshot/preservation, admission, proof consumption,
publication and received ACK/work ownership remain Native/Host responsibilities.
Preview/final bodies<=128KiB and framed JSON<=132KiB; original whitespace/escapes
count. After possible mutation publication every false/error/loss/malformed result,
including genuine RPC errors, remains unknown/retry_safe:false; genuine received
errors may drain owned work but confer no ACK or no-effect certificate. There is
no new error detail, status, refusal extension or error-class allowlist.

### 11.17 Groups

**`group.create`** (`group.create`) — params: `account_id`, `title`, `user_ids:
[id]`, `kind?: group | channel` (default group), `about?`. result: `chat_id: id`.

**`group.preview_join_by_link`** (`group.join_by_link.preview`, API1.10) — pure
core → plugin read, timeout60s, progress=false. Params are EXACT
`{account_id,link}`. Link is literal ASCII `https://t.me/+HASH` or
`https://t.me/joinchat/HASH`, HASH `[A-Za-z0-9_-]+`, total<=2048 bytes. No trimming,
normalization, escaping, alternate host/scheme, query/fragment or fetch.
Result is EXACT `{chat_id,title,about,kind,state,can_join}` with ALL fields
required, including nulls. `eligible` requires true, concrete canonical marked
PeerChannel ID, safe nonblank observed title, complete safe observed about (empty
allowed), and `supergroup`; `already_member` requires the same facts and false.
`unavailable` requires false, null ID/kind and safe observed title/about or null.
All other combinations fail. Safe text is <=32768 UTF-8 bytes with no controls,
unsafe bidi characters or unpaired surrogates. No boolean/DTO creates proof.
The marked ID is canonical decimal `-(1000000000000 + positive signed64 channel
ID)`; SDKs enforce range/canonicality independently of opaque frozen IDs.

The `group_join` helpers expose strict raw request/result/response codecs. The
separate final profile requires EXACT `{chat_id:canonicalPeerChannelId,pending:false}`;
it never narrows the frozen final DTO's optional/null chat ID or pending semantics.
Optional `data.group_join` is EXACT `{version:1,outcome:"not_performed",
basis:"not_dispatched"|"telegram_rejected",retry_safe:false}`. Specialized error
syntax is EXACT `{code,message,data}`, data EXACT `{code,group_join}`, message
`"This action did not join the group."`, strict known numeric/string code pair.
Not-dispatched permits INVALID_PARAMS/NOT_SUPPORTED/AUTH_REQUIRED/UNAVAILABLE;
Telegram-rejected permits INVALID_PARAMS/FORBIDDEN. Raw matchers reject duplicate
members, integral floats/exponents, coercion and oversized JSON; schema numeric
integer semantics alone cannot enforce original number spelling. Globally open
errors stay open. Matching syntax grants no original request/owner/sender or
actual settled refusal evidence; consumers must retain private runtime checks.

**`group.preview_create`** (`group.create.preview`, API1.9) — pure read,
core → plugin, timeout60s, progress=false. Params are EXACT
`{account_id,title,user_id}`. Result is EXACT
`{title,user_id,user_label,kind,auto_delete_seconds,can_create}`. Every field is
required; `user_label`, `kind` and `auto_delete_seconds` retain explicit null.
Kind is `basicGroup | null`; TTL is a strict integer0..2147483647 or null;
can_create is a strict boolean. True requires a nonblank safe user label,
basicGroup and observed nonnull TTL. Title and user ID exactly echo the intent.
The boolean/result is an observation, never Native proof or permission to create.

Title is nonblank exact Unicode text, <=128 UTF-16 units and <=32768 UTF-8 bytes,
without unpaired surrogates, control or unsafe bidi characters. User label uses
the same safe text predicate and <=32768 UTF-8 bytes. Protocol IDs retain their
opaque nonempty <=256-byte meaning; the future Native profile separately checks
canonical account/positive signed64 user IDs. Both SDKs enforce these new bounds
without narrowing old group.create kind/about/null policies. JSON Schema's
`maxLength` counts Unicode code points; `x-max-utf16-units` is additionally enforced
by both new codecs. No context, access hash, phone, self DTO or chat ID is exported.

`group_create.decode_preview_params/result` (Rust) and
`group_create.decode_json` (Python) validate original bodies before generic
Value/dictionary decoding. Raw body cap is131072 bytes including surrounding
whitespace; raw preview request/result envelope cap is135168 bytes. Strict raw
request/response helpers close the JSON-RPC envelope too and retain nested
member duplicates until validation. Python typed/known-type/nested/repeated
encoding preserves all three required nulls. The actual SDK preview admission
and handler result paths use these new validators; unrelated/photo transports
and frozen group.create decoding retain existing behavior.

The pure `group_create.declarations_supported` helper requires both the ORIGINAL
InitializeParams.api_version and advertised plugin API major1/minor>=9, literal
true contacts.list/chat.get/group.create/group.create.preview, and all four
registered contacts.list/chats.get/group.create/group.preview_create names. It
checks declarations only. Consumers must independently pin actual handler and
method identities/metadata, immutable negotiated capabilities, original account,
connection/run and all ownership/deadline facts from ADR0069. An old1.8 peer
leaves creation unavailable while retaining existing features. Generic major1
compatibility remains unchanged. Registration alone never advertises Native support.

The Native-only supported creation profile requires raw EXACT
`{account_id,title,user_ids,kind}`, kind literal group and one selected contact;
any about member, including null/empty, is refused. This is a future Native
consumer requirement. Frozen open group.create params/result and optional null
semantics remain unchanged in schemas and generic SDKs. Rust RawMembers/member_span
and Python group_create.raw_members permit future opt-in raw
presence/duplicate inspection before optional decoding. They create no authority.

**MAX reviewed creation (API 1.18).** MAX advertises `group.create` with
`{kinds:["group"],review_profile:2}` and `group.create.preview` with literal
`true`. Core presents a bounded choice of saved contacts for the selected
account. The plugin checks the selected contact through a fresh account-scoped
read. Its preview uses the existing result shape with `auto_delete_seconds:0`
as a fixed value for this profile. The MAX review UI omits the auto-delete row.

The final adds `x-max-create-review-id` to the closed ordinary creation params.
MAX consumes the original preview once, verifies the same contact again and
sends one creation request. The targeted `chats.get` with
`x-max-created-group-member` then checks the exact two members on a fresh chat
read before Core saves the group. Ambiguous results remain unknown and are
never retried automatically.

**`group.join_by_link`** (`group.join_by_link`) — params: `account_id`, `link:
string`. result: `chat_id?: id`, `pending: bool` (a join request was filed
instead).

**`group.invite_link`** (`group.invite_link`) — params: `account_id`, `chat_id`,
`revoke?: bool` (make a new one). result: `link: string`.

**`group.edit_title`** (`group.edit`) — params: `account_id`, `chat_id`, `title`.
result: `{}`.

**`group.edit_about`** (`group.edit`) — params: `account_id`, `chat_id`, `about`.
result: `{}`.

**`group.edit_photo`** (`group.photo`) — params: `account_id`, `chat_id`, `path?:
string` (absent = remove). result: `{}`.

**`group.preview_photo`** (`group.photo.upload`, added in 1.8) — pure read,
60 s, no progress. EXACT params `{account_id, chat_id, path}`; EXACT result
`{context, title, kind:"supergroup", current:"present"|"absent",
operation:"replace"|"set", source}`. Every field is required and objects are
closed. Present requires replace; absent requires set. `context` is exactly32
lowercase hex. Safe fresh title is nonblank UTF-8≤32768 bytes, without control,
bidi or unpaired Unicode characters. Result≤131072 bytes.

`source` is EXACT `{size, sha256, format:"png_rgb8_square_v1", width, height}`:
size is strict integer1..1048576; SHA256 exactly64 lowercase hex; strict integer
width/height160..1024 must be equal. This describes the completely validated static
opaque RGB8 PNG subset; metadata or schema validation alone cannot prove decoding
or ownership. Path is exact canonical Core-owned UTF-8≤4096 bytes, without NUL.
Native compares it literally against the original permit and never opens/stats it.
New account/chat IDs obey the existing nonempty UTF-8≤256 byte identifier bound.

Host/plugin API major1/minor≥8, exact negotiated capability, original connected
account and an actual Core-minted parent-bound permit are all required before
activation. Preview receives only the descriptor via §12.4, never file bytes or
remote upload. The final frozen `group.edit_photo` wire shape/result is unchanged:
omitted path retains removal; explicit null remains unsupported by the upload
subset. The eventual upload branch needs exact raw three-key presence plus its
actual permit/source callback and one-use native context. No caller path, digest,
source JSON or parameter body can manufacture those facts.

**`group.set_permissions`** (`group.permissions`) — params: `account_id`,
`chat_id`, `permissions: object of string → bool` (keys from the capability's
`keys` param; true = allowed). result: `{}`.

**`group.set_slow_mode`** (`group.slow_mode`) — params: `account_id`, `chat_id`,
`seconds: integer` (0 = off; one of the capability's `choices`). result: `{}`.

### 11.18 Members

**`members.list`** (`members`) — params: `account_id`, `chat_id`, `query?: string`
(`members.search`), `filter?: all | admins | banned | restricted | bots`, `limit`,
`cursor?`. result: `members: [Member]`, `next_cursor?`, `total?: integer`.

**`members.ban`** (`members.ban`) — params: `account_id`, `chat_id`, `user_id`,
`banned: bool`, `until?: ts`. result: `{}`.

**`members.preview_ban`** (`members.ban.preview`, added in 1.5) — pure read,
timeout 60 s. Params EXACT `{account_id, chat_id, user_id}`; result EXACT
`{chat_id, user_id, title, user_label, kind, state, can_set}`. All fields are
required; both new objects reject additional properties. `title` and `user_label`
are `string | null`; `kind` is `supergroup | null`; `state` is
`member | permanently_banned | unavailable`; `can_set` is boolean. Kind and state
are closed literals. The three nullable observations use the same narrow
`x-wire-preserve-null` encoding as the invite preview, including raw handler
results and repeated typed/from_wire-known-type encoding. A generic untyped
encode that already omitted nulls yields an invalid missing-field result.

Advertise and accept this preview only for actual `InitializeParams.api_version`
major 1/minor >=5, with actual negotiated preview/mutation methods and **all three**
capabilities `members`, `members.ban`, and literal boolean `members.ban.preview`.
The registry supplies only its primary key; implementing handlers and App enforce
the additional version/capability gates. API 1.4 peers keep existing features.
No fallback through hidden getter params, list semantics or no-op mutations is
allowed; the frozen `members.ban` signature/result and capability meaning stay.

The pair is one explicitly selected ordinary user observed in an existing whole
private unlinked ordinary supergroup (including a forum parent). `member` or an
exact pure permanent ban can be read-only: state alone never grants authority.
`can_set=true` requires fresh safe nonblank labels, concrete kind, supported
original state, complete native evidence and actual proof capacity. Otherwise it
is false without actionable proof. Bad/foreign/malformed reads are errors, never
synthetic unavailable success. Unavailable projects no expiry or absence of a ban.
See accepted ADR0064 for the bounded proof, permanent mask/date and settlement
contract; this foundation alone enables no ban/unban implementation.

**`members.preview_admin`** (`members.admin.preview`, added in 1.6) — pure read,
timeout 60 s. Params EXACT `{account_id, chat_id, user_id}`; result EXACT
`{chat_id, user_id, title, user_label, kind, state, rights, grantable, rank,
can_set, can_demote}`. Every field is required, and all three new object shapes
(params, result and `AdminRights`) reject additional properties.

`title`, `user_label`, `rank` are `string | null`; `kind` is `supergroup | null`;
`state` is `member | admin | unavailable`; `rights` and `grantable` are
`AdminRights | null`; `can_set` and `can_demote` are booleans. Kind and state are
closed literals. `AdminRights` is EXACTLY these eight required literal booleans:
`change_info`, `delete_messages`, `ban_users`, `invite_users`, `pin_messages`,
`add_admins`, `manage_call`, `manage_topics`. It is an observation, never an
arbitrary mutation/default-permissions map. The six nullable observations use
narrow `x-wire-preserve-null` metadata, including raw exact-handler results,
known-type and nested typed wrappers, and repeated encoding. Metadata never
appears in JSON; an untyped encode that already erased nulls is invalid.

Advertise and accept only on actual `InitializeParams.api_version` major 1/minor
>=6, actual registered/negotiated preview and setter methods, **all three exact
boolean capabilities** `members`, `members.admin`, `members.admin.preview`, and an
enabled connected nonreconnecting original running account/plugin. The registry
supplies the primary key; native/App implementers enforce the additional gates.
API 1.5 peers retain their existing features. Preview never automatically enables
the setter, issues caller-supplied authority, or changes any frozen signature.
No hidden getter fields, list-role inference, mutation probes or fallbacks.

`rights` observes a supported admin's eight values or is null; ordinary member
rights are null. `grantable` is the eight-key allowed grant ceiling or null, never
a request or default map. An unsupported profile projects null rights rather than
eight false switches. `can_set=true` requires complete original selected-pair
proof, safe nonblank fresh labels/kind, grantable values and real capacity for a
supported member promotion or admin edit. Base administrator access is explicitly
part of this profile: creator authority or a literal self `other=true` bit is
required; it is never inferred from an empty map. `manage_topics` can be true only
for the exact forum parent. `can_demote=true` implies `can_set=true`, supported
admin state and genuinely absent rank. Present-empty and nonempty ranks remain
literal read-only observations and forbid demotion. No authority/capacity means
null grantable and no proof. Read-only role/labels/rank can remain visible; unsafe
profiles have false action booleans. Bad/foreign/malformed reads are errors,
never synthetic unavailable success. See ADR0065 for the complete original-owned
proof/rights/rank/settlement contract. This foundation enables no native handler,
App or UI action, and it changes no support count.

**`members.set_admin`** (`members.admin`) — params: `account_id`, `chat_id`,
`user_id`, `admin: bool`, `rank?: string`, `rights?: object of string → bool`.
result: `{}`.

**`members.preview_invite`** (`members.invite.preview`, added in 1.4) — pure read,
timeout 60 s. Params EXACT `{account_id, chat_id, user_id}`; result EXACT
`{chat_id, user_id, title, user_label, kind, eligibility, can_invite}`.
Every field is required and both objects reject additional properties.
`title` and `user_label` are `string | null`; `kind` is
`basicGroup | supergroup | null`; `eligibility` is
`eligible | already_member | unavailable`; `can_invite` is boolean. These literals
are closed for this bounded seam. Explicit nulls survive typed and raw SDK result
wrappers, including repeated typed/from_wire-known-type encoding. An untyped
first generic `to_wire` call loses null intent and cannot recover it; the new
required-null result then fails validation instead of fabricating observations.
Generator-only `x-wire-preserve-null` metadata never appears in JSON.

Advertise and accept the preview only for actual `InitializeParams.api_version`
major 1/minor >=4, and require **all three** capabilities `members`,
`members.invite`, and the boolean `members.invite.preview` in the implementing
handler and App.
The registry's primary capability is `members.invite.preview`; the additional
handler/App/version gates grant no new meaning to the old keys. API 1.3 peers keep
existing member and folder features without the new editor. No fallback through
`members.list`, hidden `chats.get` fields, or dry-run `members.invite` is allowed.

The pair is one explicitly selected existing account contact proven to be an
ordinary user and one existing whole basic group or supported private unlinked
ordinary supergroup. Eligible requires concrete nonblank safe human labels, a
concrete kind, complete original native proof and `can_invite=true`; otherwise
`can_invite=false`. Exact IDs route internally and never serve as visible labels.
A malformed/foreign/failed read is an error. This boolean is an observation, never
mutation authority. See accepted ADR0063 for the bounded platform proof and
settlement contract; this protocol foundation alone enables no native handler.

**`members.invite`** (`members.invite`) — params: `account_id`, `chat_id`,
`user_ids: [id]`. result: `failed: [id]` (users who could not be added, e.g.
privacy).

**`join_requests.list`** (`join_requests`) — params: `account_id`, `chat_id`,
`limit`, `cursor?`. result: `requests: [{user: Contact, requested_at?: ts, about?:
string}]`, `next_cursor?`.

**`join_requests.preview_answer`** (`join_requests.preview`, added in 1.7) — pure
read, timeout 60 s. Params EXACT `{account_id, chat_id, user_id}`; result EXACT
`{chat_id, user_id, title, user_label, kind, state, requested_at, about,
can_approve, can_decline}`. All fields are required; both new objects reject
additional properties. `title`, `user_label`, `about` are `string | null`;
`kind` is closed `supergroup | null`; `state` is closed
`pending | already_member | unavailable`; `requested_at` is RFC3339 Timestamp
or null (§8.2); both action fields are strict booleans. All five nullable
observations carry narrow `x-wire-preserve-null` metadata and survive raw exact
handler results, direct/known-type/nested typed wrapper and container results,
and repeated encoding. Metadata never appears in JSON. Generic untyped encoding
cannot recover already omitted nulls; old DTO null policies stay unchanged.
No invite link, hash, importer flags, proof token or hidden getter fields enter
this result. `about` observes the literal request bio, never operator instructions.

Advertise and accept only on actual `InitializeParams.api_version` major 1/minor
>=7, compatible advertised version, all THREE actually registered/negotiated
`join_requests.list`, `join_requests.preview_answer`, `join_requests.answer`
methods, both exact boolean capabilities `join_requests`, `join_requests.preview`,
and the enabled connected nonreconnecting original running account/plugin.
Registry/SDK declarations enforce the primary key and its handler; future native
and App implementations must enforce the additional gates. API 1.6 peers retain
existing features. Handler registration or capabilities alone issue no native
proof or answer authority; list pages and action booleans are observations.
Existing `join_requests` semantics and frozen list/answer DTOs stay unchanged.

`pending` means a fresh actual pending importer was observed. Both booleans are
true only for the complete supported pair with safe fresh labels/date and actual
proof capacity; otherwise BOTH false with no proof. Ordinary existing members
are `already_member` with no action; unsupported/missing/request-not-found forms
are `unavailable`. Known safe fields can remain read-only. Malformed, foreign or
failed reads are errors, never synthetic absence. See accepted ADR0066 for the
bounded original-owned source-link proof and acknowledgement/post-state boundary.
This foundation activates no native handler, App or UI and changes no verified
support count or database schema.

**`join_requests.answer`** (`join_requests`) — params: `account_id`, `chat_id`,
`user_id`, `approve: bool`. result: `{}`.

### 11.19 Contacts

**`lookup.username`** (`lookup.username`) — params: `account_id`, `username`.
result: `contact?: Contact`, `conversation?: Conversation` (when the handle is a
group or channel). Both absent = nothing found.

**`lookup.phone`** (`lookup.phone`) — params: `account_id`, `phone`. result:
`contact?: Contact`.

**`contacts.list`** (`contacts.list`) — params: `account_id`. result: `contacts:
[Contact]`.

**`contacts.set`** (`contacts.edit`) — params: `account_id`, `user_id`, `add:
bool`, `first_name?`, `last_name?`, `phone?`. result: `{}`.

**`contacts.info`** (`contacts.info`) — params: `account_id`, `user_id`. result:
`profile: Profile`.

**`contacts.common_chats`** (`common_chats`) — params: `account_id`, `user_id`,
`limit?`. result: `conversations: [Conversation]`.

**`blocked.list`** (`blocked`) — params: `account_id`, `limit?`, `cursor?`. result:
`contacts: [Contact]`, `next_cursor?`.

**`blocked.set`** (`blocked`) — params: `account_id`, `user_id`, `blocked: bool`.
result: `{}`.

### 11.20 Profile

**`profile.get`** (`profile`) — params: `account_id`. result: `profile: Profile`.

**`profile.update`** (`profile.edit`) — params: `account_id`, `first_name?`,
`last_name?`, `bio?`, `username?`, `photo_path?: string`, `remove_photo?: bool`.
result: `profile: Profile`.

#### API1.12 reviewed own name/bio subset

The broad optional/null meanings above remain frozen. An original duplicate-free
`profile.get({account_id})` may additionally return
`profile.ext.telegram.profile_update`, or `profile.ext.max.profile_update` for
the MAX producer negotiated at API1.17 or newer, with EXACT required keys
`{version:1,can_edit,proof_id,read_id,fields}`. `can_edit:true` requires a native
64-character lowercase-hex proof, its actual positive signed64 integer read ID,
and complete known `{first_name,last_name,bio}` strings. First name is nonblank;
known absent last name/about maps to empty only in this separate edit projection.
Ordinary `Profile` nullable fields and serialization remain unchanged. Nonnull
ordinary values must agree with the corresponding edit value. False requires
proof_id/read_id/fields all explicitly null. Missing metadata means unsupported.
No arbitrary DTO null or equal-ID later read creates edit authority.

Reviewed `profile.update` params are closed: `account_id`, required closed
`review:{proof_id,read_id}`, and at least one of first_name/last_name/bio. Preserve
means absence; present null is unsupported. Empty last name/bio explicitly clears,
while first name must be nonblank. The supported local write bounds are64 UTF-16
units for names and70 for bio, valid Unicode/no NUL; preserve longer known values
without resending them. Present username/photo_path/remove_photo (even null/false)
and any extra fields are unsupported. No-op detection/consumption is runtime-owned.
The original read fixes a60-second deadline that no progress/final/status renews;
the broad method's600-second registry timeout and progress flag stay unchanged.

Reviewed success is EXACT `{profile:Profile,profile_update:{version:1,proof_id,read_id}}`.
The result tuple must match the consumed original read, profile must match the
original human self, and actual raw User ACK plus complete full-self readback must
confirm every changed field and untouched original name/bio facts. No new edit
proof is issued in final success. A bare ProfileResult is never reviewed ACK.
All shape/tuple codecs prove syntax only; future Host must correlate its actual
published original request and preserve actual Native/Host/writer/App ownership.

Optional `error.data.profile_update` is closed
`{version:1,proof_id,read_id,phase:"before_remote"|"server_refused",retry_safe:false}`.
Numeric codes and ordinary error fallback are unchanged. Strict raw matching
requires a known numeric/data.code pair, exact original tuple and error/frame
budgets4096/8192 bytes. `server_refused` uses INVALID_PARAMS only and additionally
requires future Native pinned request-local400 FIRSTNAME_INVALID/ABOUT_TOO_LONG
identity plus actual settlement. `before_remote` requires no mutation bytes and
drained original work. No serialized detail, fallback exception or returned field
alone proves refusal; unmarked possible-write loss remains unknown/nonretryable.
Reads/results<=128KiB, frames<=132KiB; duplicate/escaped-alias members and nonliteral
integer IDs are rejected before Value/DTO collapse. Existing publication/root
removal protection is reused by future runtime consumers, not granted by types.

**`profile.photos`** (`profile.photos`) — params: `account_id`, `user_id`,
`limit?`. result: `paths: [string]` (newest first).

**`stories.list`** (`stories`) — params: `account_id`, `user_id`. result:
`stories: [Story]`.

### 11.21 Privacy and security

**`privacy.get`** (`privacy`) — params: `account_id`. result: `rules:
[PrivacyRule]`.

**`privacy.set`** (`privacy`) — params: `account_id`, `key`, `value: everybody |
contacts | nobody`. result: `{}`.

**`two_factor.get`** (`two_factor`) — params: `account_id`. result: `enabled:
bool`, `hint?: string`, `has_recovery_email?: bool`.

**`two_factor.set`** (`two_factor`) — params: `account_id`, `current_password?`,
`new_password?` (absent or empty = remove), `hint?`, `email?`. result: `{}`. May
emit `auth.step` with `flow: "two_factor"`, `kind: "email_code"` and finish with
`kind: "done"`.

### 11.22 Devices

**`sessions.list`** (`sessions`) — params: `account_id`. result: `sessions:
[Session]`.

**`sessions.terminate`** (`sessions`) — params: `account_id`, `session_id?: id`
(absent = all others). result: `{}`.

### 11.23 Account

**`ghost.apply`** (`ghost_mode`) — params: `account_id`, `enabled: bool`. result:
`{}`. §17.

**`account.sign_out`** (`sign_out`) — params: `account_id`. result: `{}`. Ends the
session on the platform, deletes the plugin's local session (and calls
`secrets.delete` for what it stored), then reports `status: auth_required`.

#### Original reviewed current-session sign-out (API1.16)

`account.preview_sign_out` (`sign_out.preview`) takes exactly `{account_id}` and
returns required closed `{version:1,can_sign_out,self,proof_id,read_id}`. Supported
`self` is `{user_id,display_name}`: a positive canonical signed64 decimal user ID
and safe nonblank Unicode label (at most4096 UTF-8 bytes). Unsupported previews
must explicitly encode `self`, `proof_id` and `read_id` as null. No phone, path,
key/hash, authorization/device selector or token is exposed.

Require original negotiated major1/minor>=16, both active methods, literal
`sign_out.preview:true` and exactly
`sign_out:{review_profile:1,scope:"current_authorization",local_suspend:"disable_cleanup_on_ack",future_auth_token:"discard"}`.
A reviewed `account.sign_out` takes exactly `{account_id,review:{proof_id,read_id}}`
and succeeds only with `{sign_out:{version:1,proof_id,read_id}}` matching the
original consumed tuple. Proof is64 lowercase hex; read/final IDs are original
published positive signed64 RPC integers. Required nulls, duplicate/escaped member
aliases and original request/response correlation are checked before broad DTO or
Empty projection in both SDKs. Bodies<=128KiB and frames<=132KiB count original
whitespace/escapes. Legacy AccountParams/Empty and typed-default/absent/optional-null
ACK behavior stay unchanged outside this reviewed profile; any present non-null
optional ACK is strictly validated. Reviewed missing/null/bare ACK refuses.

Success retains the documented effect: one original current-session remote logout,
exact owned local session/runtime-key cleanup and source-bound `auth_required`.
The local account is durably disabled first; safe unknown/partial cleanup never
retries remote logout or silently reenables it. Original runtime/namespace cleanup
capabilities and actual lifecycle/writer/sender/SQLite/keyring closure belong to
Native/Host, not these DTOs or a generic Empty result. Other-device revocation,
account/cache/history/outbox deletion, Core settings credential deletion, hidden
postread/retry and future-token persistence are outside this operation.

The existing plugin-to-core callback accepts the declared strict cleanup extension
`secrets.delete({account_id,key,sign_out:{proof_id,read_id,final_id}})->{}`. The
callback's own JSON-RPC ID remains an ordinary RequestId (including SDK `p-N`
strings); the embedded read/final IDs are positive signed64 integers. Presence
of `sign_out`, including null, selects strict extension validation. Allowed syntax
keys are only `api_hash`, `proxy_username`, `proxy_password`; Host independently
requires the originally captured present key subset, account birth/runtime-secret
generation and exact pending original final's one-shot grant. A declared extension
cannot supply namespace/value/path or manufacture permission. Plain legacy callback
params/results remain unchanged; no secret enumeration or new callback method is
introduced. Generic callbacks during retirement cannot bypass the actual Host
continuation. Combined final acknowledgement additionally requires genuine original
LoggedOut, completed local cleanup and committed original authentication-state
observation; a received remote ACK alone is insufficient. Conformance keeps its
existing safe skip and never synthesizes reviewed logout or cleanup authority.

### 11.24 Stickers

**`stickers.recent`** (`stickers`) — params: `account_id`, `limit?`. result:
`stickers: [Sticker]`.

**`stickers.favorites`** (`stickers.favorites`) — params: `account_id`. result:
`stickers: [Sticker]`.

**`stickers.packs`** (`stickers`) — params: `account_id`. result: `packs:
[StickerPack]` (installed, in the account's order).

**`stickers.pack`** (`stickers`) — params: `account_id`, `pack_id`. result: `pack:
StickerPack`, `stickers: [Sticker]`.

**`stickers.search`** (`stickers.search`) — params: `account_id`, `query`,
`limit?`. result: `packs: [StickerPack]`.

**`stickers.install`** (`stickers.manage`) — params: `account_id`, `pack_id`,
`installed: bool`. result: `{}`.

**`stickers.set_favorite`** (`stickers.favorites`) — params: `account_id`,
`sticker_id`, `favorite: bool`. result: `{}`.

**`stickers.thumb`** (`stickers`) — params: `account_id`, `sticker_id`. result:
`path?: string`.

**`stickers.clip`** (`stickers.play`) — params: `account_id`, `sticker_id`. result:
`path?: string` (the full animated/video file).

**`stickers.send`** (`stickers.send`) — params: `account_id`, `chat_id`,
`sticker_id`, `reply_to?`, `topic_id?`, `silent?`, `schedule_at?`. result:
`message: Message`.

### 11.25 GIFs

**`gifs.list`** (`gifs`) — params: `account_id`, `limit?`. result: `gifs: [Gif]`
(saved/recent).

**`gifs.search`** (`gifs.search`) — params: `account_id`, `query`, `limit?`,
`cursor?`. result: `gifs: [Gif]`, `next_cursor?`.

**`gifs.thumb`** (`gifs`) — params: `account_id`, `gif_id`. result: `path?`.

**`gifs.clip`** (`gifs`) — params: `account_id`, `gif_id`. result: `path?`.

**`gifs.send`** (`gifs.send`) — params: `account_id`, `chat_id`, `gif_id`,
`reply_to?`, `topic_id?`, `silent?`, `schedule_at?`. result: `message: Message`.

### 11.26 Custom emoji

**`emoji.custom_files`** (`custom_emoji`) — params: `account_id`, `ids: [id]`.
result: `files: object of id → string` (path; missing keys = unavailable).

**`emoji.packs`** (`custom_emoji`) — params: `account_id`. result: `packs:
[StickerPack]` (`kind: emoji`).

**`emoji.pack`** (`custom_emoji`) — params: `account_id`, `pack_id`. result:
`pack: StickerPack`, `stickers: [Sticker]`.

**`emoji.animated`** (`emoji.animated`) — params: `account_id`, `emoji: string`.
result: `path?: string` (the big animated version of one standard emoji).

## 12. Requests (plugin → core)

The core implements these; a plugin may call them any time after `initialize`. They
time out on the plugin's side after `default_timeout_seconds` (60 s, §4.6); the
plugin then sends `$/cancelRequest` and treats the call as `TIMEOUT`.

### 12.1 Secrets

**`secrets.set`** — params: `account_id`, `key: string`, `value: string`. result:
`{}`. Stored in the keyring; returned in `account.start.secrets` from then on.

**`secrets.delete`** — params: `account_id`, `key: string`. result: `{}`.

### 12.2 Events as requests

Any event name (§10) may be sent as a request; the core replies `{}` when the
event has been ingested, or an error if the params were invalid
(`INVALID_PARAMS`). See §16.

### 12.3 Vendor methods and events

Every method and event name not in the registry MUST be of the form
`x-<plugin-id>.<name>` (`x-telegram.export_chat`); the un-prefixed namespace is
reserved for future minor versions, and a receiver answers an unknown un-prefixed
method with `METHOD_NOT_FOUND`. In v1 the core calls no vendor methods on its own and
ignores (logs) vendor events; vendor names exist so that a plugin, its tests and a
future "plugin actions" UI have a collision-free space. The same prefix rule holds
for capability keys (§14.3) and `ext` (§8.5).

### 12.4 Group photo source (API1.8 foundation)

**`sources.group_photo`** (`group.photo.upload`) — local read/transfer, 30 s,
no progress. EXACT params `{account_id, parent_request_id}` where parent_request_id
is strict integer1..i64::MAX, never the `RequestId` string union, bool or float.
EXACT result `{path, source, review_context, bytes_base64, remaining_ms}`; all five
fields are required and closed. Source/path bounds are those in §11.17.
remaining_ms is strict integer1..600000. Result≤1572864 bytes.

Both nullable fields MUST be literal null for an actual `group.preview_photo`
parent. For an actual final `group.edit_photo` parent both MUST be non-null:
review_context is the captured lowercase32hex native context and bytes_base64 is
canonical padded standard base64, no whitespace, ≤1398104 ASCII bytes, with decoded
length EXACTLY source.size. Zero padding bits are required. The source descriptor,
path and context must equal the actual original parent; phase comes from that
parent/permit, never JSON. JSON Schema expresses shape/literals/bounds/null-pair
relations; narrow raw/typed codecs additionally enforce strict integer tokens,
UTF-8 bytes, square dimensions, title safety, canonical pad bits and decoded size.
Raw decoding must reject duplicate fields and enforce the actual encoded result
caps before a generic JSON object can erase duplicate presence or whitespace size.

There is no source service, file IO, private permit or automatic callback in this
foundation. Pure SDK comparison helpers supply no authority. Activation requires
Core's actual live parent Pending, original initialized connection/account interval,
private non-Clone permit attached at writer publication, one callback admission,
original600s deadline and retained FD/source/storage/drain ownership through actual
work settlement. Preview transfers no bytes; final transfers one completely
reverified immutable snapshot. Native uses only that snapshot; no second callback,
path reopening, source release, retries or later filesystem attestation is implied.
See ADR0068 for ownership, decoder and settlement requirements.

## 13. Errors

A JSON-RPC error object with a **numeric `code`**, a human `message` (English, for
logs; the UI shows its own text keyed by `data.code`), and a `data` object with a
**string `code`** and code-specific fields:

```json
{"code": -32003, "message": "Too many requests", "data": {"code": "FLOOD_WAIT", "seconds": 37}}
```

| numeric | `data.code` | meaning | `data` extras |
| --- | --- | --- | --- |
| -32700 | `PARSE_ERROR` | The frame was not valid JSON. | |
| -32600 | `INVALID_REQUEST` | Not a valid JSON-RPC object (or a batch array). | |
| -32601 | `METHOD_NOT_FOUND` | Unknown method. | |
| -32602 | `INVALID_PARAMS` | Params failed validation or are semantically wrong. | `field?: string` |
| -32603 | `INTERNAL` | Anything unexpected. | |
| -32800 | `CANCELLED` | The request was cancelled via `$/cancelRequest`. | |
| -32001 | `NOT_SUPPORTED` | The platform or this plugin cannot do this; the capability is missing or a param needs a missing capability. | `capability?: string` |
| -32002 | `AUTH_REQUIRED` | The account must sign in first. | |
| -32003 | `FLOOD_WAIT` | Rate-limited by the platform. | `seconds: integer` (R) |
| -32004 | `NOT_FOUND` | The chat, message, user, … does not exist or is not visible. | `kind?: string` |
| -32005 | `FORBIDDEN` | The platform refused: no rights, too old to edit, paid tier needed, blocked. | `reason?: string` |
| -32006 | `NETWORK` | The platform is unreachable or the connection dropped mid-call. Retryable. | |
| -32007 | `TIMEOUT` | The request exceeded its timeout (raised by the core; a plugin may raise it for a platform-side timeout). | |
| -32008 | `UNKNOWN_ACCOUNT` | `account_id` is not started on this plugin. | |
| -32009 | `UNAVAILABLE` | The account is started but currently `unavailable` or `connecting`; try later. | |

Rules:

- `data.code` is authoritative for behaviour; the numeric code mirrors it (the
  mapping is fixed by this table). Both are **open enums**: a later minor version
  may add codes, and `schemas/errors.json` accepts any non-empty string and any
  integer (`KnownErrorCode`/`KnownNumericCode` list the ones defined here).
  Receivers MUST accept an unknown `data.code`, treat it as `INTERNAL` and keep the
  string for logs. Emitters only use codes from this table within a major version;
  platform detail goes into extra `data` fields, not into new codes.
- `FLOOD_WAIT` MUST carry `seconds`. The core shows a countdown and does not retry
  before it elapses.
- A plugin MUST NOT answer a missing feature with an empty success result. Missing
  feature ⇒ `NOT_SUPPORTED`. The core never calls a method whose capability the
  plugin did not declare, so a plugin only sees this for param-level capabilities.
- Errors in notifications cannot be reported; log them to stderr.

The OPTIONAL API1.9 `data.group_create` detail is EXACT
`{version:1,outcome:"not_created",basis:"not_dispatched"|"telegram_rejected",retry_safe:false}`.
All fields are required; extras, duplicates, nulls, unknown versions and coercions
are invalid. For this specialized syntax only, the error is EXACT
`{code,message,data}`, data is EXACT `{code,group_create}`, and the response is
EXACT `{jsonrpc:"2.0",id,error}`. Numeric/string codes must agree with the table:
not_dispatched permits INVALID_PARAMS/NOT_SUPPORTED/AUTH_REQUIRED/UNAVAILABLE;
telegram_rejected permits INVALID_PARAMS/FORBIDDEN. Message is a fixed local
safe constant, <=256 UTF-8 bytes, never untrusted UI text. Raw error cap4096 bytes;
raw error-response cap8192 bytes, including whitespace. `decode_refusal_*` parses
strict syntax; `match_refusal_*` additionally requires the caller's fixed local
expected message. Typed matchers validate their closed DTOs but cannot recover
raw duplicates already lost by a generic decoder. Use the original raw frame
matcher before any positive classification. No specific wire message literal is
introduced; consumers choose a fixed safe local constant, never remote text.

These pure validators yield serializable DTOs only. They neither prove that a
request was sent nor correlate a payload ID with a pending request, attest sender
completion or create a private settled-refusal reference. Existing open generic
error decoding stays open, and optional detail accessors check syntax only.
Locally constructed, translated, timeout, cancelled, draining, foreign, malformed
or merely equal generic errors cannot establish no creation. All creation
failures are nonretryable regardless of ordinary error-code retryability.

Future Native may emit the detail only after all actual original tasks/senders
settle, with genuinely never-dispatched work or the exact original received
CreateChat denial from ADR0069's closed allowlist (CHAT_TITLE_EMPTY,
INPUT_USER_DEACTIVATED, TTL_PERIOD_INVALID, USERS_TOO_FEW, USER_RESTRICTED).
Future Host must match the actual original pending group.create ID/method/account/
plugin/connection/run/handshake and retain drain ownership before yielding private
nonserialized settled-refusal evidence. Future App must require that evidence,
its original live attempt/deadline and all owned Native/Host/App/DB work settled,
then emit ADR0069's exact normalized failure on both transports. None of those
runtime obligations is implemented by this protocol foundation.

The optional native error detail `data.group_photo_upload` is EXACT
`{version:1, phase:"before_remote"|"upload_only", final_dispatched:false,
retry_safe:false}`. All fields are required and closed. A valid detail has meaning
only on the actual correlated settled photo job's error response proving no final
invocation began. Invalid/missing/contradictory detail grants no pre-final certainty;
it never permits retry. Standard error codes and unrelated codecs are unchanged.
The SDK's optional typed accessor returns none for malformed details while retaining
ordinary error interpretation and raw extras.

## 14. Capabilities

### 14.1 Shape

`initialize` returns `capabilities`, an object mapping **capability key → `true` or
a parameter object**:

```json
{
  "capabilities": {
    "edit": {"window_seconds": 172800},
    "send.album": {"max": 10},
    "polls.create": {"quiz": true, "multiple": true, "anonymous": true, "max_options": 10},
    "reactions.set": true,
    "typing": {"actions": ["typing", "recording_voice", "uploading"]}
  }
}
```

- A key that is absent (or `false`) is **not supported**.
- `true` means supported with default parameters, except `group.photo.upload`.
- An object means supported with these parameters. Each parameterised key lists its
  parameters below. Existing keys retain their defaults and `true` policy.
- `group.photo.upload` accepts only the closed exact object
  `{source:"host_bytes_v1", image:"png_rgb8_square_v1", max_bytes:1048576}`
  (or false to declare disabled). Missing/true/truthy values, unknown/missing
  fields, wrong types/literals/limits grant no support. This known property never
  falls back to the generic open Flag object grammar. It supplies no source permit,
  mutation authority or `send.file`/source-release implication.
- Capabilities are per plugin process and static between `initialize` calls.
  Facts that vary per account at runtime (a premium tier) belong in `Profile`
  (`is_premium`) or in `reactions.available`, not here.

### 14.2 The rule

**If the core calls a method whose capability is missing, the plugin MUST fail
with `NOT_SUPPORTED`.** The same holds for a *parameter* gated by a capability (a
`schedule_at` without `send.schedule`). There is no silent no-op. The UI hides or
greys out the control, so a user never sees that error in normal use; the
conformance suite checks it.

The gated parameters are machine-readable: each registry row
(`schemas/methods/registry.json`, `ch_protocol::METHODS`) lists them as
`gated_params: [{param, capability, equals?}]`. `param` is a dotted path into the
params (`reply_to.quote_text`; a `[]` segment means any element,
`reactions[].custom_emoji_id`); the parameter is "present" when the value at that
path is neither absent nor `null`, and — when `equals` is set — equals it (`kind =
"voice"` needs `send.voice`, `revoke = false` needs `delete.for_me`). A present gated
parameter without its capability ⇒ `NOT_SUPPORTED` with `data.capability` = the key,
before any work is done. Both SDKs and the core enforce from this one table; the
prose in §11 is informative. Gates that depend on state rather than on a parameter
(`edit.caption`: the message has media) stay with the plugin.

A plugin that declares a capability MUST implement every method listed for it. The
conformance suite calls each one.

### 14.3 Registry

`schemas/capabilities.json` is the machine-readable list. Parameters are shown as
`{param: default}`.

**Sending and messages**

| key | gates | params |
| --- | --- | --- |
| `messages.get` | `messages.get` | |
| `send.entities` | `entities` on `messages.send`/`send_file`/`edit` | `{types: [all Entity types]}` — which entity types can be *sent* |
| `send.schedule` | `schedule_at` | |
| `send.schedule_file` | `schedule_at` on `messages.send_file` | Boolean 1.19 capability for the exact single-file queue receipt, used with `send.file` and `send.schedule`. |
| `send.silent` | `silent` | |
| `send.no_webpage` | `no_webpage` | |
| `send.effects` | `effect_id` | |
| `quote_reply` | `reply_to.quote_*` | |
| `comments.send` | `comment_to` | |
| `send.file` | `messages.send_file` | `{max_bytes: 2147483648, mp4_video?: boolean, source_release?: "on_success"}`. `mp4_video: true` opts in to native video for supported MP4 attachments selected by the desktop file picker. An explicit send-as-file still sends a document. The optional lifetime promise is separate from upload support (§15). |
| `send.voice`, `send.video_note`, `send.spoiler`, `send.as_file`, `send.ttl` | the matching `send_file` options | |
| `send.album` | `messages.send_album` | `{max: 10}` |
| `send.schedule_album` | `schedule_at` on `messages.send_album` | Boolean 1.20 capability for an ordered grouped queue receipt. |
| `edit` | `messages.edit` (text) | `{window_seconds: null}` (null = no limit) |
| `edit.caption` | editing a media caption | |
| `edit.media` | `path` on `messages.edit` | |
| `delete` | `messages.delete` with `revoke: true` | `{window_seconds: null}` |
| `delete.for_me` | `messages.delete` with `revoke: false` | |
| `forward` | `messages.forward` | |
| `forward.drop_author` | `drop_author` | |
| `pin`, `unpin` | `messages.pin`, `messages.unpin` | |
| `seen_by` | `messages.seen_by` | |
| `translate` | `messages.translate` | |
| `transcribe` | `messages.transcribe` | |
| `history.jump_to_date` | `history.around` | |
| `history.sample_before` | `history.sample_before` | Bounded timestamp preview |
| `history.fill_gap` | `history.fill_gap` | |
| `media.download` | `media.download` | |
| `media.download_bounded` | `max_bytes` on `media.download` | Boolean 1.19 capability for a verified native transfer limit. |
| `media.download_bounded_http` | `max_bytes` on `media.download` | Boolean 1.20 MAX capability for a bounded original object with an exact HTTP size. |
| `media.search` | `media.search` | `{kinds: [photo, video, music, voice, document, link]}` |
| `avatars` | `avatars.download` | |

**Reactions, polls, bots**

| key | gates | params |
| --- | --- | --- |
| `reactions.set` | `reactions.available`, `reactions.set` | `{max: 1}` reactions per message by this account |
| `reactions.custom` | custom-emoji reaction keys | |
| `paid.react` | `reactions.paid`, `reactions.paid_balance` | |
| `reactions.who` | `reactions.who` | |
| `reactions.effects` | `reactions.effect` | |
| `reactions.unread` | `reactions.list_unread`, `reactions.read` | |
| `polls.create` | `polls.create` | `{quiz: false, multiple: false, anonymous: false, max_options: 10}` |
| `polls.vote` | `polls.vote` | |
| `polls.close` | `polls.close` | |
| `bots.commands` | `bots.commands` | |
| `bots.buttons` | `bots.press_button` | |

**Read state, presence, drafts, scheduling, threads**

| key | gates | params |
| --- | --- | --- |
| `read_receipts` | `read.send_receipt` | |
| `typing` | `typing.send` | `{actions: [typing]}` |
| `presence` | the plugin emits `presence` events | |
| `mentions.unread` | `mentions.list_unread`, `mentions.read` | |
| `pins.list` | `pins.list` | |
| `drafts.sync` | `drafts.save`, `draft.changed` | |
| `scheduled` | `scheduled.list`, `scheduled.delete`, `scheduled.send_now` | |
| `scheduled.edit` | `scheduled.edit` | |
| `replies.list` | `replies.list` | |
| `topics` | `topics.list`, `topics.upsert` | |
| `topics.manage` | `topics.create`, `topics.edit` | |
| `topics.pin` | `topics.pin` | |

**Chats, folders, groups, members**

| key | gates | params |
| --- | --- | --- |
| `chat.get` | `chats.get` | |
| `chat.sync` | `chats.sync` | |
| `chat.flags` | `chats.set_flags` | |
| `chat.pin`, `chat.mute`, `chat.archive`, `chat.mark_unread` | the matching flag | |
| `chat.clear` | `chats.clear_history` | `{revoke: false}` |
| `chat.leave` | `chats.leave` | Optional API1.13 reviewed object: review_profile1, delete:false, exact ordered basicGroup/supergroup/broadcast kinds; literal true grants no reviewed subset. |
| `auto_delete` | `chats.set_auto_delete` | `{choices: [0, 86400, 604800, 2678400]}` |
| `chat.reorder_pinned` | `chats.reorder_pinned` | Optional exact reviewed profile (§11.15). |
| `chat.reorder_pinned.preview` | `chats.preview_pinned_order` | Literal boolean; read-only complete main-list review. |
| `folders` | `folders.list`, `folders.synced` | |
| `folders.matching` | typed Folder representation | Added in 1.3; paired with folders, not mutation authority (§9.5). |
| `folders.manage` | `folders.create`, `folders.rename`, `folders.delete` | |
| `folders.edit` | `folders.set_chats` | |
| `folders.rules` | `folders.set_rules` | Optional exact reviewed profile (§11.16). |
| `folders.rules.preview` | `folders.preview_rules` | Literal boolean; read-only original folder rules. |
| `group.create` | `group.create` | `{kinds: [group]}` |
| `group.join_by_link.preview` | `group.preview_join_by_link` | Literal boolean; API1.10 pure invite preview (§11.17). |
| `group.create.preview` | `group.preview_create` | Boolean; API1.9, pure creation intent preview (§11.17). |
| `group.join_by_link` | `group.join_by_link` | |
| `group.invite_link` | `group.invite_link` | |
| `group.edit` | `group.edit_title`, `group.edit_about` | |
| `group.photo` | `group.edit_photo` | |
| `group.photo.upload` | `group.preview_photo`, `sources.group_photo` | Exact closed host_bytes_v1/png_rgb8_square_v1/max_bytes1048576 object; API1.8. |
| `group.permissions` | `group.set_permissions` | `{keys: [send_messages, send_media, send_stickers, send_polls, embed_links, invite_users, pin_messages, change_info]}` |
| `group.slow_mode` | `group.set_slow_mode` | `{choices: [0, 10, 30, 60, 300, 900, 3600]}` |
| `members` | `members.list` | |
| `members.search` | `query` on `members.list` | |
| `members.ban` | `members.ban` | |
| `members.admin` | `members.set_admin` | |
| `members.invite` | `members.invite` | |
| `members.admin.preview` | `members.preview_admin` | Boolean; API 1.6, members and members.admin required (§11.18). |
| `members.ban.preview` | `members.preview_ban` | Boolean; API 1.5, members and members.ban required (§11.18). |
| `members.invite.preview` | `members.preview_invite` | Boolean; API 1.4 and both members keys required (§11.18). |
| `join_requests` | `join_requests.list`, `join_requests.answer` | |
| `join_requests.preview` | `join_requests.preview_answer` | Boolean; API 1.7, join_requests also required (§11.18). |

**Contacts, profile, privacy, account**

| key | gates | params |
| --- | --- | --- |
| `lookup.username` | `lookup.username` | |
| `lookup.phone` | `lookup.phone` | |
| `contacts.list` | `contacts.list` | |
| `contacts.edit` | `contacts.set` | |
| `contacts.info` | `contacts.info` | |
| `common_chats` | `contacts.common_chats` | |
| `blocked` | `blocked.list`, `blocked.set` | |
| `profile` | `profile.get` | |
| `profile.edit` | `profile.update` | Optional API1.12 reviewed object: exact review_profile1 and ordered first_name/last_name/bio fields; literal true grants no reviewed subset. |
| `profile.photos` | `profile.photos` | |
| `stories` | `stories.list` | |
| `privacy` | `privacy.get`, `privacy.set` | `{keys: []}` |
| `two_factor` | `two_factor.get`, `two_factor.set` | |
| `sessions` | `sessions.list`, `sessions.terminate` | |
| `ghost_mode` | `ghost.apply` | |
| `sign_out` | `account.sign_out` | |
| `auth.interactive` | `auth.begin`, `auth.submit`, `auth.cancel` | |

**Stickers, GIFs, emoji**

| key | gates | params |
| --- | --- | --- |
| `stickers` | `stickers.recent`, `stickers.packs`, `stickers.pack`, `stickers.thumb` | |
| `stickers.send` | `stickers.send` | |
| `stickers.search` | `stickers.search` | |
| `stickers.manage` | `stickers.install` | |
| `stickers.favorites` | `stickers.favorites`, `stickers.set_favorite` | |
| `stickers.play` | `stickers.clip` | |
| `gifs` | `gifs.list`, `gifs.thumb`, `gifs.clip` | |
| `gifs.send` | `gifs.send` | |
| `gifs.search` | `gifs.search` | |
| `custom_emoji` | `emoji.custom_files`, `emoji.packs`, `emoji.pack`, `custom_emoji` entities | |
| `emoji.animated` | `emoji.animated` | |

Unknown capability keys returned by a plugin are ignored (a newer plugin on an
older core). A plugin MAY declare vendor keys as `x-<plugin-id>.<name>`; the core
stores them for the UI's `ext` consumers and never acts on them.

## 15. Media, files and transfers

- **No bytes on the wire.** Files move through the filesystem. The plugin writes
  into the account's `cache_dir` (from `account.start`) and passes **absolute
  paths**; the core reads them. The core gives the plugin absolute paths of the
  user's files for uploads.
- Every path a plugin emits MUST be inside its `cache_dir` or `state_dir`. The core
  rejects anything else (the DTO is dropped and logged). This is the one thing that
  keeps a misbehaving plugin from pointing the UI at `~/.ssh`.
- `cache_dir` belongs to the core's media cache: it enforces size limits and the
  user's "clear cache". **Files there can disappear at any time.** A plugin MUST
  tolerate a missing file and re-download on the next `media.download`; it MUST NOT
  keep anything irreplaceable there. `state_dir` is never purged.
- Layout inside `cache_dir` is the plugin's business; `<chat_id>/<message_id>.<ext>`
  is a fine convention. File names MUST NOT be derived from user-controlled text
  unsanitised.
- Thumbnails SHOULD be fetched eagerly (they are small) and reported through
  `Media.thumb_path` or `media.ready`. Full files are fetched on `media.download`,
  or eagerly within the `auto_download` limits from `account.start`, reported via
  `media.ready`.
- Progress: for every long `media.download` / `messages.send_file` /
  `messages.send_album`, emit `transfer.progress` with `request_id` set to the
  request's id at least every 500 ms while bytes move. The core draws the ring and
  resets the request's timeout on each one.
- Cancellation is `$/cancelRequest` for the request (§11.0). On cancel, delete any
  partial file.
- **Optional upload-source lifetime promise (API 1.2).** A plugin MAY advertise
  `send.file: {source_release: "on_success", ...}`. It MUST then send a successful
  `messages.send_file` response only after all reads of that request's source
  have completed, all source handles (including duplicated handles) are closed,
  and all tasks which may access that source have settled. It MUST NOT retain
  permission to read or reopen the source later for that request. Future separately
  authorized requests remain separate operations. Independent copies in the
  plugin's cache and already copied in-memory data are unaffected.
  The parameter is an **open string**: only the exact case-sensitive value
  `on_success` is recognized. Unknown strings keep ordinary upload support but
  grant no source release authority. Boolean `send.file: true`, `{}`, an absent
  parameter, null or a malformed non-string value never imply this promise.
  Malformed known parameter shapes fail schema/conformance validation; a receiver
  that tolerates them at runtime MUST still fail closed for the promise, without
  treating an otherwise enabled upload capability as an opt-in. Do not globally
  tighten the capability handshake or reject unrelated object parameters.
  An error, timeout, cancellation, progress of 100%, message event or delivery
  state `Sent` is not a successful-response lifetime proof. The promise alone is
  not permission to unlink: the core still needs an exact validated successful
  attempt, source identity and absence/detachment of its live references/readers.
  Nothing here transfers ownership of an original user-selected file or permits
  deleting state files. Without this opt-in, successful upload replies carry no
  new input-file lifetime guarantee. The existing cache eviction rule above
  applies only to `cache_dir`, not upload source paths.
- Stickers, GIFs and emoji files are cache content too (`stickers.thumb`,
  `gifs.clip`, `emoji.custom_files`, `reactions.effect`, `emoji.animated`): same
  rules, same directory.

## 16. Backpressure and batching

- Batch bulk events: `messages.upsert`, `conversations.upsert`, `contacts.upsert`
  carry arrays. Aim for **≤ 100 items or ≤ 1 MiB per frame**, whichever comes
  first; the hard cap is the 16 MiB frame limit.
- During initial sync (thousands of chats, many pages of history) send bulk events
  **as requests** (§12.2) and keep **at most 4 in flight**; wait for the core's
  `{}` before sending more. The core answers when the batch is in the database, so
  this paces the plugin to what the core can ingest. Live updates can stay
  notifications.
- Prefer breadth first: emit every conversation (with `last_message_at`) before
  any history, so the chat list is usable within seconds, then `conversations.synced`,
  then recent messages per chat as the platform hands them out. Do not pre-fetch
  deep history unprompted; the core asks with `messages.fetch_recent` when a chat is
  opened.
- Coalesce `presence`: never more than one event per user per 500 ms.
- Respect the platform's rate limits yourself and surface them as `FLOOD_WAIT`;
  the core will not hammer a method that just returned one.
- The core processes one plugin's frames in order, so the `conversations.synced`
  that follows a batch of `conversations.upsert` is applied after them.

## 17. Ghost mode

Ghost mode is a global switch that suppresses outgoing read receipts and typing
across connected accounts. Platforms can also report the account offline.

The core enforces it: while ghost is on it **does not call** `read.send_receipt` or
`typing.send`, on any plugin, and it hides "online" from outgoing presence. A plugin
bug therefore cannot leak a receipt.

Plugins participate too, through `ghost.apply` (`ghost_mode` capability) and the
`ghost` flag in `account.start`, because some platforms flip an account online as a
side effect of *any* activity (sending a message, fetching history). A plugin with
`ghost_mode` MUST, while ghost is on:

- keep the account's status reported to the platform as offline, re-asserting it
  after every operation that could flip it (sending, reacting, editing);
- not send read receipts or typing even if asked (defence in depth; answer `{}`);
- not mark stories or media as viewed where the platform tracks that.

API 1.17 adds the `ghost_mode: {"presence":"best_effort"}` profile for platforms
that control online visibility themselves. It uses the same `ghost.apply` request
and result. Successful enable on a connected account acknowledges its offline
request. Account startup or reconnect reapplies the saved preference once.
Disable stops suppression and sends no presence update. This profile retains the
read, typing and view protections, and the UI always displays the platform's
online visibility limitation. Advertise the profile only to a core that supports
API 1.17 or newer. A missing capability still receives core-side suppression and
the same visibility warning.

## 18. Versioning and stability

- `api_version` is **semver**. This document is `1.20.0`. The core and the plugin
  each state theirs in `initialize`; they are compatible when the **major** versions
  are equal. (The amendments listed under "Changes since the first draft" were made
  before anything shipped and did not bump the version.)
- Within a major version every change is **additive**: new optional methods,
  events, capability keys, enum values and fields. Nothing is removed, renamed or
  retyped; no required field is added; defaults never change. A plugin written
  against 1.0 keeps working on a 1.8 core and vice versa.
- **Unknown fields are ignored on both sides**, in params, results, DTOs and the
  manifest. Schemas say `additionalProperties: true` wherever that applies. Never
  fail on a field you do not know, except the explicitly closed new
  `members.preview_invite`, `members.preview_ban`, `members.preview_admin` and
  `join_requests.preview_answer` params/results and the new `AdminRights` observation (§11.18).
  Existing shapes stay open.
- **Unknown enum values**: a receiver MUST treat an unknown `kind`/`type`/`state`
  value as `other`/unknown and keep going (render the message as text, skip the
  entity). Emitters SHOULD only use values from this document within a major
  version; new values arrive with a minor version. The bounded preview kind and
  eligibility/state literals (§11.18) are explicitly closed and reject unknown values.
- Methods are never required retroactively. The required set is fixed for v1:
  `initialize`, `shutdown`, `ping`, `account.start`, `account.stop`,
  `messages.fetch_recent`, `messages.send`.
- A minor bump (such as 1.2.0) means something was added; a plugin can detect it from the
  core's `api_version` in `initialize` and use the addition when present. A patch
  bump clarifies text or schemas without changing the wire.
- **Deprecation**: a feature slated for removal in the next major is marked
  deprecated in the spec and schemas (`"deprecated": true`) at least one minor
  version earlier; the core keeps **supporting the previous major version for at
  least 12 months** after the next major ships, and announces the end date in the
  release notes.
- Every schema file carries `$id` under `https://contacthub.dev/schemas/v1/…`. A
  new major gets a new path.

## 19. Trust model

- A plugin runs **as the user**, with the user's privileges, as a child process of
  the core. There is no sandbox in v1. Anything the user can do, a plugin can do.
  Therefore: before a third-party plugin is enabled, the app shows who published it
  and warns that it will have full access to that account's messages, contacts and
  media, and to the user's files.
- Isolation that *is* enforced: a plugin never touches the database, the keyring
  or another plugin's directories through the API. It gets its own `state_dir`,
  `cache_dir`, settings and secrets, and nothing else from the core. Paths it emits
  are validated (§15). Frames are size-limited; requests are timed out; a hung or
  crashing plugin is restarted and never takes the app down.
- Secrets flow only through `account.start` (in) and `secrets.set` (out), never
  through logs. Plugins MUST NOT write secrets to stderr.
- The core identifies plugins by directory and manifest `id`; there is no
  signature verification in v1. Install only plugins you trust, from sources you
  trust. Built-in plugins get no privileges that third-party plugins lack.
- Network: the plugin owns its connection to its platform (and its proxy
  settings). The core does not proxy traffic and does not know the plugin's
  credentials beyond what the settings form holds.

## 20. Checklist for a new plugin

1. Write `plugin.json` (§3.2). Pick an `id`, a brand colour, the `auth_methods` and
   a `settings_schema` with `x-secret` on tokens.
2. Implement NDJSON JSON-RPC on stdio (§2). Read stdin on its own thread; write
   stdout under a lock; log to stderr.
3. Answer `initialize` with your capabilities (§14): start small and honest.
4. Implement `account.start`/`stop`, `ping`, `shutdown`.
5. Emit `status`. If sign-in is interactive, drive `auth.step` (§7).
6. On connect: `conversations.upsert` (all chats) → `conversations.synced`;
   `contacts.upsert`; then live `messages.upsert`, `messages.deleted`,
   `message.edited`, `read.*`, `presence`.
7. Implement `messages.fetch_recent` with cursor paging and `messages.send`.
8. Add capabilities one at a time, each with every method it gates.
9. Run `ch plugin test ./my-plugin`: handshake, schemas, declared capabilities,
   error codes, idempotent sync.
10. Write a README with your capability table and known gaps.
