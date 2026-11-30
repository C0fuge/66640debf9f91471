# ADR 0051: Cached historical sticker-send receipts after restart

Accepted by primary, 2026-11-30. Isolated successor to ADR0049/0050; no candidate
is production before its dependencies and full paired cloud gates pass. Exactly
ONE additional App read, candidate74 after71+two pack reads. No native/API/capability
expansion, no raw permission persistence and no new dispatch/ingest path.

## Exact descriptive read

listStickerSendReceipts({accountId,limit:32,cursor:string|null}) has required nullable
cursor; missing is invalid. Offline/disabled accounts work without Host/caps/self
or any native call, download, History hydration or outbox write.
Exactly FIVE required outer fields:
{accountId,source:'cachedJournal',historicalOnly:true,items,nextCursor}.
Each item exactly EIGHT required fields:
{sendId,thread,destinationTitle,status,messageId,errorCode,createdAt,updatedAt}.
Local sendId is32hex; original recorded thread IDs are DISPLAY ONLY. destinationTitle
is nullable literal cached title ONLY when current rowid/birth/kind still matches,
otherwise null. Dates are canonical decimal millisecond strings, not native timestamps.

Status is actual durable queued|sending|sent|refused|unknown; pending is never a
journal row. Every item has sendId; only sent has exact positive-i32 native messageId.
Queued/sending/sent errorCode null, refused static definite non-unknown code, unknown
outcomeUnknown. These are historical saved states, not live-worker claims. No request
key, hashes, native/document data, target JSON/row keys, History permission, path,
run/context stamp or sendContext is returned. A row/cursor is never admission,
point-intent recovery, resend or message-navigation permission.

## Current namespace ownership is separate from the historical sender

Capture actual current AccountStorageObservation through the existing asynchronous
Accounts issuer before starting paged database work. This initial issuance is not
a fallback replacement for an earlier captured owner. Reacquire only its genuine
binding for bounded SQL work and use one actual
read transaction. Owner/stop/removal before/after the transaction and final adoption;
no replacement owner heals an old read/cursor. No filesystem lease during UI waits.
Journal plugin/account birth must match captured persisted namespace. Malformed,
contradictory or oversized owner/row/null data refuses WHOLE page, not fake empty.
Gone/replaced destination removes its title, not the immutable historical receipt.

This independently issued cached-history permission does not renew ADR49 sendContext
or assert that today's run/document authority was the historical sender. Actual
revocation during this read/cursor refuses. Explicit new read may capture a genuinely
new current owner after safe rearm. Real account deletion cascades the journal;
recreated account has no old rows. Restore/import activation is a separate design.

## Bounded pagination, storage and actual work

Use shared pinned FOUR actual metadata jobs/Life/Directory and bounded read helper,
no account write lane. Lost caller does not release actual SQL work early; shutdown
closes admission and drains real workers. No native/data mutation occurs in the read.

sticker_send remains an ordinary rowid table. First snapshot captures account
max(rowid) high-water, orders rowid DESC and uses exclusive before-rowid with
rowid<=high-water. Later admissions stay excluded until explicit Refresh. No OFFSET,
clock ordering, unbounded counts or full iteration. Add only index
ix_sticker_send_account ON sticker_send(account_id) in NEXT numbered migration15
(if still free); do not rewrite shipped14 or add sequence fields. SQLite's ordinary
secondary-index final rowid tie-breaker is source-proved; cloud EXPLAIN must actually
verify the index/no temp sort plus bounded-visit evidence.

Opaque cursor registry128/fixed5min/no live eviction binds original owner/account/
high-water/exclusive boundary without a lease or document. Query33 rows to emit32
and actual nextCursor. The cutoff freezes admission membership/order, not mutable
receipt phases across pages: each page shows its own current saved states. A short
slice is complete only within that captured admission cutoff; empty never proves
no earlier send. Existing target JSON raw bytes<=4096 before
decode; all returned rows validated, title UTF8<=4096 and whole page<=256KiB.
Future VACUUM/maintenance/activation must invalidate cursors; none is added here.

## UI and cloud evidence

One explicit Past sticker attempts account-tools section with Read/Refresh/More,
literal saved destination/date/status and clear historical-only notice. No automatic
read on focus/scroll, resend, message jump, Native IO or reconstruction of original
permission. Show cold refused/unknown after existing known FULL startup normalization;
never claim a current worker from a saved sending label. Preserve composer active
receipts and all text/reply/file/caption/jobs/outbox; RU/EN375/keyboard/focus.

Required cloud gates: real reopen queued->refused/sending->unknown visible without
old keys; keyset/high-water under inserts/time rollback, no missing/duplicate rows;
real EXPLAIN and bounded visits; malformed/owner mismatch whole-page refusal;
actual owner/rebirth/revocation between SQL and projection, expired/foreign/capacity
cursor; four held jobs/caller-loss/drain; no Host/frame/History/outbox/FS mutation or
permission leakage; actual browser new-client past receipts/offline/disabled account,
literal labels, pagination and preserved drafts. All prior full gates retained.
No local runtime/build/tests/dependencies or real accounts. Actions only.
