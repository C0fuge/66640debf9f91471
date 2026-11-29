# ADR 0026: original-owner pinned-message preview panel

Status: primary integration review accepted for isolated implementation,
2026-11-30. Depends on the complete ADR0025 plugin gate before activation.

Add exactly one typed App read, bringing CoreOperations to37:
listPinnedMessages({thread, limit, cursor: string|null}). Limit is1..100.
Return {thread, items: PinnedPreview[], nextCursor:string|null}. Preview has
messageId, topicId, direction, sentAt (decimal milliseconds), senderName,
text, entities, mediaKind and safe attachment metadata matching Attachment.
No rowKey, raw paths, reply context, parsed owner grant or mutation input.
The plugin API/SDK/schema and database remain unchanged.

An App-owned service admits at most four jobs, with actual permits and directory
lifetime retained through real work despite caller loss. Capture the Accounts
observation before metadata/network, and Host's original running-account child
cancellation token/capability Arc before RPC. Validate existing exact chat/topic
under a short original-generation lease; release it before network. Call only
typed pins.list under the existing pins.list capability. Validate bounded distinct exact-scope messages/cursor, then
reacquire only the original observation and recheck destination identity during
bounded projection. Recheck original revocation/run after projection and before
return. A replacement generation never supplies permission for an older result.
No cache/ingest/reference/cursor-table write. Ghost read-only usage sends no
receipt. A remote cursor is only read-pagination metadata passed unchanged to
the same plugin/thread; it cannot authorize a filesystem open or future write.

Shutdown closes admission, cancels network and drains actual jobs before Core
and directory teardown. No storage lease crosses a network await. Projection
workers retain the actual permit/directory and original lease until completion;
an abandoned async waiter cannot release them early.

Show a capability/method-gated Pinned messages header button. The full-thread-key
panel fetches on open and explicit Refresh/Load more, preserves escaped content,
limits the displayed list to256 entries/eight pages, and shows honest loading,
error, stale-run and capacity states. Late results cannot replace a different
account/topic panel. No automatic mutation or navigation. Full jump-to-message
navigation requires a separately reviewed history-window operation and remains
pending; a preview panel alone is not complete pinned UX parity.

Checks cover exact original owner/run, equal-time replacement, malformed/foreign
data and cursor, unavailable capability, no receipts/writes, caller loss and
actual shutdown drain. UI/browser checks cover pagination/refresh/error, account
switch and desktop/mobile layout. Full required gates stay remote. Real accounts,
sessions, legacy data and power/VPN settings remain untouched.

## Pre-gate integration review

The backend/UI builders and independent cross-review completed in isolated
worktrees. Integration fixes use the existing borrowed Host-error conversion,
refuse forward-compatible unknown Direction before projection, retain the actual
Host future/permit/directory through cancellation settlement, and conceal spoiler
attachment metadata until explicit reveal. Native tests include original-owner
replacement, four held RPCs/caller loss, ignored cancellation and blocked actual
projection drain. Browser coverage includes pagination, malformed/empty results,
account/run changes, mobile layout, draft preservation and reveal invalidation.
Telegram and MAX profile/contact reads were independently checked against frozen
schemas and pinned native constructors/opcodes. No contract expansion beyond this
App read. Light AST/Node syntax/diff checks passed; complete Rust, dependency,
browser and build execution remains for the combined cloud batch.

## Verification

Integrated sourcee5bde7b/public4e2824e passed full Verify46316723398:
655 workspace tests, native D-Bus/no-default/strict Clippy/builds/conformance,
UI104 SDK89 fake9 MAX253 Telegram320 and eight Chromium scenarios. Exact545
build sources matched; actual CLI/Tauri archive and success summaries checked.
All29 screenshots compared, seven changed/new images inspected including mobile
and concealed spoiler metadata. This accepts the preview checkpoint only; full
pinned navigation/media actions remain pending.
