# Linux desktop notification handoff

## Implemented working-tree path

The production Linux Tauri entrypoint starts a zbus 4.4.0 consumer of
`org.freedesktop.Notifications`. Demo mode never starts this consumer.
Only Core `DesktopIncoming` events can issue notification candidates. That opaque
Linux event retains its original logical-owner observation; a renderer, raw
unbound sink, local service result, cache read or outbox result cannot create one.
The ordinary Core `Ingested` event remains unchanged.

The exact allowed incoming event kinds are `messages.upsert` and
`reaction.changed`, with an explicit optional `live` boolean (default false).
Initial snapshots, history reads, action results and SDK helpers without an
explicit live marker remain silent. New messages must be newly inserted,
incoming, not deleted and not scheduled. Reactions must change an existing
outgoing message, with a positive count delta on a non-self ordinary reaction.
No-ops, removals, paid reactions and mixed aggregates marked `mine=true` do not
establish an external reaction and remain silent. This conservative policy can
miss an external reaction when the account selected the same reaction.

Telegram 1.46.0 live callback provenance is tagged at the pinned Telethon
MessageBox boundary: socket inputs may be live; account/channel difference
recovery and recovered objects later flushed from buffers stay historical.
Post-sync connection readiness is revoked across disconnect/reconnect, including
reaction hydration in flight. Unknown Telethon versions keep ingestion running
but fail closed for live hints. This intentionally depends on pinned private
MessageBox methods; a Telethon upgrade must review that boundary and its tests.
Catch-up remains enabled. MAX direct-versus-buffered callback classification
is implemented at its adapter boundary. MAX has no
`reaction.changed` producer in its current adapter: MAX messages work through
this path, but native MAX reaction alerts require a separately verified upstream
reaction event mapping. No cached reaction inference or polling was added.

Every candidate carries a distinct `(accountId, chatId, topicId)` key and retains
source revocation. D-Bus `replaces_id` merges alerts only within that key.
The native service bounds pending/displayed alerts to 128 each, pins the daemon's
unique owner, filters signal senders, clears IDs on reconnect, and drains events
while offline. It does not replay missed alerts. Calls and cleanup have bounded
deadlines. A daemon which ignores or rejects CloseNotification can retain a
stale generic alert; its action no longer has app authority.

Saved settings control global enablement, reactions, sound and account
exclusions. Disabled/disconnected/reconnecting accounts, removed chats/topics,
chat mute state and local notification overrides are checked at selection,
delivery, displayed-alert cleanup and click consumption. Finite mutes expire
against current time. Unknown inherited platform mute policy cannot be derived
from the current nullable Conversation DTO; explicit cached mute fields and
local overrides are authoritative here. Topic DTOs have no separate mute field.

No message body, sender, chat title, avatar, reaction glyph or account label is
sent to the desktop daemon. Bodies are always generic. Sound uses freedesktop
`suppress-sound` and `sound-name` hints, subject to daemon support and its own
quiet-hours policy. Message `silent` also disables sound. Native labels are
currently English.

Clicking `default` queues a source-bound target, emits a wake event, and raises
the main window. The renderer subscribes before consuming the pending target
and also checks it at startup. Consumption revalidates policy and source again;
selection resolves the exact account/chat and cached topic, including archived
chats. No read receipt, inline reply or message mutation is sent by this path.

## App-lock integration contract

The lock service sets notification suppression before exposing the locked state
at startup or during a lock transition. Successful unlock releases that flag.
Ghost mode uses a separate flag. Either flag suppresses delivery.
Transitions revoke existing candidates and clicks. Ingest arrival timestamps
also exclude queued events that arrived before the last transition. Sync
continues while the window is locked.

Native delivery checks suppression before and after the asynchronous Notify
call, closes a revoked returned ID immediately, and rechecks displayed entries
on a 250 ms tick. D-Bus cannot retract a method already in flight: a generic alert
may briefly appear while locking, and cleanup depends on the daemon accepting
CloseNotification. A strict no-transient-alert lock contract needs an awaited
delivery/drain barrier coordinated with the lock owner. The lock overlay must
also guard renderer navigation already consumed before locking; this hook does
not implement the lock screen or erase existing UI selection.

## Preferences compatibility

The existing settings dialog retains draft/Cancel/Save behavior. Preferences add
`notifications: {enabled, reactions, sound, excludedAccounts}`. Historical stored
v1/v2 documents missing this subdocument read enabled defaults without rewriting
storage. New saves require the complete subdocument, preventing old
appearance-only saves from silently re-enabling notifications or clearing
account exclusions. At most 64 unique valid account IDs are accepted; the full
stored JSON remains below 8192 UTF-8 bytes. Corrupt preferences suppress delivery.

## Verification and remaining integration

One focused independent review found and closed the legacy-save reset and
Telegram recovery-provenance issues. The in-flight remote-delivery race remains
an explicit lock integration limit, mitigated by immediate post-call revocation.

No current-user D-Bus, native app, accounts, credentials or application data were
accessed. No heavy/full application build or suite, push, staging, commit or Git
metadata mutation was performed.

Light checks: changed Rust parses through rustfmt; Python/JSON/TOML syntax;
generated Python SDK drift and isolated SDK live-marker roundtrip; three focused
UI contract tests with native imports replaced by throwing stubs; and a std-only
compile/run of the actual suppression-hook source proving revocation across fast
lock/unlock. Six focused offline Telegram tests against the pinned dependency
passed, covering real MessageBox recovery paths, buffered flush, unsupported
versions and readiness across hydration/reconnect. Added Rust boundary, reaction delta, mute, grouping and preference
regression tests remain unexecuted pending integration.

The existing preferences suite could not run with the available Node strip-only
runtime (TypeScript parameter properties need the project's tsx dependency).
Full TypeScript checking and visual settings-dialog inspection remain pending:
this worktree has no UI node_modules/tsc. No runtime/build success is claimed.
After integrating the independent work, run the normal isolated Actions gates,
the focused Rust and UI tests, and an isolated private D-Bus fake notification
service test (Notify replacement, owner restart, forged signals, close failure,
click routing, lock during an in-flight call). Inspect the changed settings UI in
that isolated build. Finally verify action activation/sound on the target desktop
under separately authorized synthetic accounts.

The broader rebuild wishlist is not all implemented here: inline reply, mark-read,
avatars, taskbar flash and unread tray badges remain separate work. The existing
tray lifecycle is reused unchanged.
