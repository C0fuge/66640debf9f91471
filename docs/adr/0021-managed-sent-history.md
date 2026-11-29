# ADR0021: immutable logical history for native file delivery

Status: root reviewed before isolated implementation, 2026-11-29. Base6734050
passed Verify46290931206 (610 workspace checks). Production remains50428c4/App36.
No physical Source reclamation, reference detachment or resource release is
activated by this scope. No RPC/SDK/public Rust type changes.

## Required logical contract

Before a future actual Source collector removes an exact terminal canonical
outbox reference, preserve its known delivery and idempotency metadata. Append
schema0010 with an immutable managed_sent_receipt: stable client/outbox/Source/
stage/birth/dispatch/producer identifiers, exact owner+birth+thread+original path,
original Source fingerprint and canonical params, actual native result IDs/digest,
a bounded version1 Sent OutboxItem snapshot, timestamps. It has no active-source
foreign key and remains logical history after future actual compaction. It is
never a source reader, replay/claim/IO/FileClosed/absence/quota permission.

The actual native successful response settlement may insert this record only
when its exact current canonical Outbox is Sent and native result/Source/birth/
producer/dispatch lineage matches, in the same known FULL transaction. A real
unpromised peer may produce truthful SENT delivery history while reader closure
remains unknown; native observation/physical cleanup still requires its separate
actual on_success promise and opaque current observation. Wrong/malformed/error/
unmatched/failed-projection observations do not write Sent history. Existing
identical history is idempotent; a collision or different original intent is a
refusal, never replacement. No metadata/status record constructs an observation.

## Immutable schema and bounded readers

Guard original owner/account birth and complete existing lineage at insertion;
keep the original identity, params, native IDs and snapshot immutable. Updates
refuse. Deletion while the original account exists refuses; normal account FK
cascade is metadata removal only, with no file authority. Historical client,
stage and original path collisions must prevent Source/birth/outbox reuse even
when active outbox/Source records are later compacted. Leave earlier migrations
unchanged and test atomic upgrade, failure rollback and idempotent replay.

Lookups are selected indexed records, bounded in SQL before loading Rust strings,
with no total-history256 cap. Validate version1 original typed canonical request,
Source identity/owner/path/thread, native IDs/digest and Sent snapshot. Preserve
all nullable status/progress fields and exact logical item IDs. Return only a
Sent OutboxItem for descriptive reads. A missing/malformed/foreign/mismatched
record never becomes fresh admission or a retry. Schema/history length never
converts into current namespace equality or freed resources.

Existing get_by_client_id and exact get_matching_admission may fall back to this
logical history when the active row is absent, before fresh run/rights/byte/FD
checks. Exact owner/client/thread/canonical intent remain mandatory for matching
admission; an unrelated caller cannot adopt a foreign receipt. Generic enqueue
must reconcile only an exact retained receipt or refuse a historical collision,
without creating an echo or wire operation. Queued/sending mutation paths do not
reconstruct active OutboxRow/Source/dispatch authority from history. No new RPC
or frontend fields are needed.

## Activation boundaries and checks

All active Source/publication/attempt records, actual files, catalog negatives
and charges remain unchanged in this implementation. Do not delete terminal
outbox rows or detach message/cache references in production yet. Startup does
not reopen/resend or reconstruct native/FS authority from receipts. A future
collector separately needs the actual current native observation, original owner
and verifier, real writer/reader/kernel/flock exclusion, complete semantic/index
coverage and aliases, exact canonical reference snapshots, durable intent/failure
fences and negative recovery, consuming FD-close outcome and exact quota/catalog/
registry settlement. Uncertain Sources stay charged even if their named stage
is absent; separate independent FS/DB caps are insufficient for their union.

Use actual synthetic native helpers for runtime history tests: known native
success preserves receipt AND every original resource; a deleted active row,
changed bytes and stopped run still permit exact logical status without resend;
wrong scope/intent and historical enqueue collisions refuse; failed/unpromised
responses keep honest delivery/reader distinctions; cold reopen cannot mint IO
or native observation. SQLite-only schema tests exercise exact lineage, immutable
history/collisions/owner cascade, >256 independent logical receipts, bounded
malformed reads and upgrade/reapply/failure. Real data and sessions remain out of
all tests; heavy checks run only in Actions. Full gates/artifacts before promotion.

The version1 DTO requires every nullable field to be present (explicit null is
preserved), and the reader rejects non-object roots and unknown fields. Indexed
SQL CASE bounds apply before text allocation. The outbox-ID collision guard also
blocks automatic rowid reuse after future compaction: that later collector must
pair removal with a separately reviewed historical-aware allocator. This scope
never deletes active outbox rows in production, so allocation behavior is unchanged.

Initial gate46293735703 passed all new Core/DB history cases and UI/Python/browser
checks. It found two existing App regressions, fixed without weakening their
assertions: logical history is not an active outbox row, and the historical
identity guard must allow actual no-op extraction updates used by bounded
reference backfill. Real identity changes still refuse. Existing16-file Ready
removal assertions remain unchanged; add a direct SQL no-op regression check.

Outbox wall-clock timestamps may move backwards. The snapshot preserves exact
created_at/updated_at and the receipt preserves those same values; settled_at
must be nonnegative, not artificially ordered after creation. An actual delayed
native helper test covers a future creation timestamp without changing the host
clock. Native delivery must not roll back merely because wall time changed.
