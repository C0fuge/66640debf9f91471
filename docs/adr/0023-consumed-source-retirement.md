# ADR0023: actual end-to-end retirement of a consumed successful Source

Status: root reviewed before isolated implementation, 2026-11-29. Base45e41f1
contains verified logical history plus capacity/clock changes still in gate.
Production remains50428c4/App36. Activate only after all prerequisite/full Source
gates and actual artifacts. No RPC/SDK/frontend operation/type additions.

## Original live observations, never descriptive factories

Only the actual correlated native response, its original current promised
on_success producer and known matching FULL canonical Sent settlement can supply
the existing opaque NativeSourceObservation. Extend its private descriptive
payload with bounded actual canonical message media and owned full media_file
metadata read back in that settlement; do not infer them from a later receipt.
Unpromised/failed/projection-failed/late revoked/cold SQL/history never constructs
this observation. Logical delivery history stays independent and truthful.

An actual bounded automatic Core cleanup worker fairly selects that registry
observation through an opaque one-use reservation. Resolve Accounts' binding for
its ORIGINAL captured observation before queueing FS work; a new same-label Gate
cannot adopt it. Before durable intent, a temporary veto may restore that same
observation for local cleanup consideration, never send retry. Once intent may
have committed, any error permanently retains negative uncertainty. No Source,
reader, closed, absent or cleanup authority is reconstructed from IDs/bools/JSON.
Counted jobs and original bindings live through lost waiters/interrupted drains;
idle wakeups carry descriptive keys only and do not retain Core/Accounts cycles.

Actual Ready->Claimed->Consumed phase publication replaces manifest inodes.
Capture a private phase-owned metadata close observation only in that actual
publisher: original held namespace/metadata, real replace, nlink0, sync/readback,
and actual explicit drop of previous and temporary metadata descriptors. Preserve
bounded original negative inode history. This describes those actual owned FD
drops only; it neither closes other readers nor permits pruning. Source retirement
can consume matching phase observations only together with genuine current
reader/kernel exclusion and its actual final consuming ClosedSource outcome.
Missing/foreign/ambiguous history vetoes; no cold SQL recreation or key-list prune.

## Current ownership, coverage and exact canonical references

The actual worker reserves its real inline FULL slot before the exclusive
reference writer, then holds genuine Core/kernel/current reader exclusion,
original owner binding, stage flock, independently verified Consumed manifest,
original Source identity/intent/namespace, full hash/EOF and actual file metadata.
Require one exact original promised settled attempt, immutable Sent history,
protected linked birth and current registry observation. A phase label or process
exit is never reader closure. All existing semantic/coverage/backfill/alias and
revocation checks remain necessary; bounded scans use stable key cursors.

Normal native ingest creates THREE deliberate Source references: canonical Sent
outbox.params.path, confirmed message.media.path and its full media_file row.
Derive only these exact owned slots from the original actual native observation
and fresh exclusive DB snapshot. Require unchanged canonical media/owner/message
identity, exact current path/consumer revisions and matching owned cache metadata;
cache last access and delivery/text-only updates cannot loosen media identity.
Any extra message/version/extension/cache/alias, malformed consumer, incomplete
coverage or ambiguity vetoes. No caller exception lists or arbitrary JSON scrubs.

Atomically detach only these exact terminal owned references and create Source
intent under the real exclusive FULL writer. Preserve remote attachment metadata
so on-demand download still works; immutable Sent status/idempotency survives.
Publish the actual message/outbox changes through the existing bus only after
known FULL completion. A failed consumer projection never supplies these slots.

## Durable journal, actual FD close and exact final settlement

Append schema0011 (earlier migrations unchanged) for immutable Source journal
identity, monotonic intent/marked/bytes_absent/stage_absent descriptions and
immutable retained uncertainty. Guard exact original Source/birth/dispatch/
producer/Sent lineage and bounded metadata. Reference fences block new/ambiguous
path writes while a Source journal is pending. Actual critical FULL error probing
includes this journal: stop ingress/Host visibly on ambiguous pending durability.

Use concrete consuming FS typestates, not result-provider traits: real mark,
unlink, file/directory sync, held inode/nlink/fingerprint/name checks, exact
metadata/stage removal and actual drop of ALL original byte/metadata/flock/stage
reader descriptors. Only this actual close forms private ClosedSource. Retain
actual parent anchors for final absence/root checks; no parsed phase/receipt or
NotFound branch may manufacture it. Keep actual current owner/stop checks at
physical and FULL edges. Any failure drops real FDs before negative handoff.

After actual close, known FULL stage_absent still retains active Source/birth/
journal/charge. Settle original catalog byte/current metadata plus matching actual
phase metadata observations FIRST, with real ClosedSource and a fresh excluded
scan. Then known final FULL compaction may remove only exact active lineage,
birth/attempt/journal, preserving Sent history. Registry settlement also consumes
the actual original close outcome. No logical broadcast frees a replacement
selection; capacity comes only from the real completed chain/current negative
checks. Catalog/final FULL/registry uncertainty remains conservative. Empty
producer metadata can compact only with no remaining attempts, without claiming
process drain or forgetting any unpromised/unknown source.

Locked pre-Host cold startup atomically hands ANY pending Source journal into
retained uncertainty and keeps its original Source/birth/charge. It never resumes
physical work or reconstructs observations. Unbound/foreign/malformed startup
vetoes. The actual Core directory owner remains alive through every real FD and
unknown startup worker result. Capacity includes Source pending/retained negatives;
missing named files never free their charge, live or cold.

Active outbox rows use implicit ROWIDs today. Before compaction, include an
indexed historical-aware checked allocator in actual insertion so new operations
cannot reuse old status IDs. Preserve older migration seed behavior when history
schema is absent. No fake queued row or active Source reconstruction from history.

## Required actual verification

Real promised native readers and all local descriptors must close before success;
exercise300 send/retire cycles, all three canonical refs, extra history/aliases,
changed canonical media, response before local Consumed completion, unpromised/
failed/malformed/revoked/cold results, lost callers, owner/root ABA and interrupted
drains. Actual physical/FULL/catalog/registry failure edges and cold handoff at
every phase must retain uncertainty and capacity. Verify stable Sent status,
historical ID allocation, actual App16 limits/caption/text/no repeat and unchanged
browser gates. Test probes may pause or fail real work only, never supply a fake
successful FD/closure/catalog result. Heavy builds and tests only in Actions.

## Metadata cohort refinement reviewed before code

Atomic replacement's old unlinked manifest inode can be reused by a subsequent
copy while its Source is still pending. Preserve atomic publication. Join actual
owned metadata descriptor-close observation with an opaque genuine reader-
quiescence event emitted only by the real scoped guard's drop, after all earlier
tracked readers closed and while actual kernel ownership still exists. Later
scopes cannot reopen that unlinked metadata through supported ordinary paths;
Native Source operations receive bytes only. Unbound/unknown cohorts remain
inert. This actual joined ClosedPhaseMetadata may settle only its exact old
metadata origin before final Source close. It never closes a native reader or
releases Source bytes/stage/charge. New allocation refuses unresolved cohorts
before inode reuse; no caller bool/setter, parsed epoch, receipt or key-list prune.
Final Source close retains every other original prerequisite above. Actual held
old metadata reader and overlapping copy tests are mandatory.

Initial implementation checkpoint contains actual phase-owned metadata close,
genuine reader-quiescence events, bounded exact metadata-origin settlement and
actual canonical message/cache snapshots in known native settlement. Its cloud
gate precedes implementation of Source reservation/journal/detachment/physical
close/final settlement. No Source bytes/stage/charge reclamation is active yet.

## Schema0011 shape reviewed before SQL implementation

managed_source_retirement has source_id PK/deferred NO ACTION Source FK, unique
stage_id/client_id/path/retirement nonce, birth_nonce, dispatch_id/nonce,
producer_nonce, original account/plugin/birth/chat/topic, version1, original
fingerprint_json (64KiB), canonical_evidence_json (1MiB), response_digest64,
phase intent/marked/bytes_absent/stage_absent and nonnegative timestamps. Original
identity/evidence immutable; phase advances one step. Insert requires exact
retained Source, protected linked birth, positive original on_success attempt,
producer/current original owner and immutable Sent history. It rejects legacy
retirement/Ready/retained conflicts. No phase is a closure grant.

managed_source_retained mirrors that identity/evidence, last_phase and retained_at;
insert requires the exact still-present journal and original Source/birth/owner.
It is immutable and preserved while its account exists. Pending journal deletion
requires exact negative handoff or stage_absent; Source deletion while pending
before stage_absent or while retained refuses. Account cascade is metadata only;
runtime removal still needs actual Source/FD barriers. All source resource
compaction helpers later require actual ClosedSource, never these SQL labels.

Negative reference fences use the same bounded extraction as Ready: pending
Source journals reject new/updated references and ambiguous consumer rows.
Admission/birth reuse against pending/retained identities refuses. Indexed bounded
runtime/startup readers and aggregate256/1MiB budgets are mandatory before runtime
activation. This append is metadata only until the actual journal/negative startup
writers and consuming full Source chain are implemented and fully gated.

### Root review: revocation during already-admitted bookkeeping

The actual gate46300902253 exposed a regression in the existing real
claim/removal/flock test. PhaseMetadata must not add a fresh owner-revocation
condition to Claimed->Consumed local bookkeeping: the original live storage
lease prevents account destruction, and consume independently matches the
canonical already-retained admission. Ready->Claimed continues to require the
original nonrevoked owner and actual byte checks. Metadata FD identity/content,
namespace, durable replace, nlink and explicit close checks remain unchanged.
A revoked phase close never supplies Source/native cleanup permission.

### Negative startup integration checkpoint

Locked pre-Host startup now validates Source journal/retained rows under bounded
combined metadata limits, original parsed stage/publication identity, current
account and exact dispatch/producer/immutable Sent lineage. Only the original
FULL connection may atomically copy exact pending identity into immutable
retained uncertainty and delete the matching journal. No physical file is opened,
no native observation is restored, and every phase remains negative. Existing
Source rows supply the single recovered namespace barrier. Pending/retained
Source records veto capacity and account removal; critical FULL failure probes
include pending Source journals. Actual native fixture tests exercise each cold
phase and normal-durability/foreign-owner/budget refusal. Source cleanup worker
and resource release remain inactive.

### Root review: historical-aware active outbox IDs

Before active-row compaction, actual insert_outbox must choose a checked positive
ID above both indexed active outbox IDs and immutable Sent-history outbox IDs
inside its existing reference-write savepoint. Caller IDs stay ignored. Earlier
schema versions without history retain ordinary insertion; missing history in a
version that requires it refuses insertion. Exhausted signed IDs refuse without
a queued row or reference residue. This changes no public API shape or logical
Sent lookup and never recreates an active operation from historical JSON.

### Concrete Source coordinator checkpoint (isolated, not yet verified)

The actual Core now composes one bounded automatic scheduler, with Weak Sources
and the existing weak Accounts issuer. It skips unbound/expired directory owners
without consuming observations; an actual counted worker independently reserves
FULL before real reader exclusion and original binding/FS proof. Selection moves
only the actual private native observation into a nonclone reservation. A
pre-intent Busy or known rollback can restore that same observation; unknown
commit, lost worker or physical work cannot restore it.

Canonical slots are independently re-read from current exact outbox/message/cache
rows and immutable validated history; all seven consumers must have complete,
clean, unblocked extraction and typed semantic checks. A stable composite-cursor
walk opens actual targets of every other reference and vetoes aliases to either
original bytes or metadata. Exact owned reference detachment uses real bounded
trigger revalidation, then creates the Source journal in one actual FULL commit.
Only then do concrete consuming Source FD typestates mark/unlink/sync/remove and
explicitly close both metadata opens, bytes, stage and flock. Its actual original
exclusion/kernel scope stays last in the closed outcome until parent anchors close.

Known stage_absent retains Source/birth/attempt/charge. Actual close first settles
exact catalog origins and a fresh excluded scan, then final FULL compacts active
lineage and unused producer metadata while preserving immutable Sent history.
Registry removal consumes that actual opaque outcome. Post-intent errors attempt
negative handoff and trigger actual visible storage-failure control, including
catalog/registry uncertainty. No schema/API/RPC/SDK/UI surface changes are added
here. Physical tests include real descriptor probes, 300 native send/GC cycles,
monotonic historical operation IDs, preserved unrelated Ready data and injected
physical failures. Full cloud verification and further concurrency/failure review
are still required before any production promotion.

### First physical gate and next concrete checks

Gate46303953808 compiled the complete Source coordinator and passed UI/Python/
Chromium plus all unrelated workspace targets. Four Core tests failed because
the newly extended synthetic peer incorrectly assumed messages.send_file carries
a client_id. The pinned real parameter struct deliberately has no such field.
Correct the isolated fixture to select actual exposure by the original path and
read its real retained client identity; no protocol change or weakened assertion.
Also add actual four-source batching under a held reader, extra-consumer veto,
lost cleanup waiter/cancelled shutdown and post-pause stop rechecks. Waiting for
cleanup in tests includes a real capacity observation so a registry read cannot
pretend the final exclusion/parent descriptors have already closed.

### Concrete FULL-failure extension

Add actual deferred-constraint commit failures at Source intent, marked, bytes
absence, stage absence and final active compaction. Never treat the storage
failure signal as FD closure: await real jobs, then independently probe actual
handles and original retained lineage/history/no replay. An unknown initial
intent FULL explicitly triggers actual failure control even if the negative
SQL probe currently sees no pending row; no ordinary read becomes a durability
fallback. Before physical edges, repeat owner/stop/exclusion checks after any
test pause. Positive native cleanup also asserts the real three-slot graph and
current metadata FD opens/actual closes, rather than only descriptive counts.

### Actual native cycles and test instrumentation review

Gate46304625090 passed all300 actual native send/GC cycles, real descriptor
closure, physical failures, four-source batching and lost-waiter/interrupted
shutdown tests. One extra-consumer test timed out before its requested alias
probe: its arbitrary extension shape can be rejected by conservative extraction
earlier. Use an actual message_version snapshot from the confirmed Source media
through the existing DB writer instead. It is a valid typed consumer which must
reach the live inode-alias veto; deleting only that real snapshot permits the
same original native observation to progress. Keep every resource/history/FD
assertion. No production check or gate is removed.

### Actual App composer integration gate

The existing native App fixture now reports API1.2 only when it explicitly
advertises the supported on_success promise; its actual file read still closes
before every reply. Older/unpromised fixtures remain unchanged. Exercise17 real
App choose/copy/claim/enqueue/native-send/GC cycles: actual capacity must reopen
past16, inventory slots must actually disappear, exact literal captions/copied
bytes remain, missing active rows resolve through immutable Sent history, repeated
accepted intent never opens/resends, and changed caption conflicts. This uses
existing public operations and adds no runtime operation, type or source factory.

### Root review: bounded deferred cleanup work

Before promotion, avoid repeated whole-file hashes for immutable missing canonical
observations or unchanged vetoed reference graphs. Missing/noncurrent native
canonical metadata is an idle scheduling veto only. Repeat current canonical
metadata checks before expensive physical verification, retaining every later
check. After a pre-intent Busy, remember only the observed reference revision and
a bounded five-minute retry deadline; these are negative scheduling hints, never
Source/FD/close/permission objects. Real reference changes wake consideration
promptly; otherwise avoid rehashing unchanged graphs on the250ms scheduler tick.
Read the revision under actual counted kernel accounting through the FULL seam,
retaining that real scope until the actual transaction result settles, including
lost waiters. Every selected attempt still independently rechecks the original
native observation/binding, reader exclusion, namespace, full hash, references
and all durable/physical edges. No parsed clock or deadline can close or release
anything. Actual-reader Busy before metadata observation remains cheaply retryable.

### Root review: append-only deletion revision fix

Inspection found that the original consumer DELETE triggers remove managed_ref_row
without advancing managed_ref_clock. Deferred cleanup therefore cannot observe a
removed veto promptly, and stable range readers cannot distinguish those deletes.
Append schema0012 with an idempotent AFTER DELETE managed_ref_row trigger advancing
the existing checked clock in the SAME transaction. Earlier migrations and index
formats remain unchanged; no new tables, grants, DTOs or operations. Actual
rollback rolls back the clock too. Test11->12 upgrade/reapply, real typed version
removal, rollback and preservation of other reference rows. This revision remains
a negative scheduling/consistency hint, never closure or resource authority.

### Actual deferred-hash regression gate

Gate46308141734 passed every functional case except the new unchanged-graph
hash-count assertion (four callbacks instead of two). Early canonical metadata
can predate reference backfill; remember the actual known inspected alias-page
revision even when a physical alias veto returns Busy. This is a negative-only
scheduling output, never a scan/reader/closure grant. Preserve the same live
walk and all per-page revision checks. The regression also independently checks
that the reference clock really remained unchanged during its observed interval.


### Final primary review and complete gate

Source dc39f63/public514a5d8 passed full Verify46309224099, workspace642 and all
required remote gates. Exact532 source/mode inventory, downloaded summaries,
actual CLI/Tauri binary archive and24 images were checked. Primary review of the
complete chain found no remaining integration blocker: actual native and
original account authority are required; real descriptor/exclusion lifetimes
survive caller loss; actual catalog settlement precedes final FULL compaction;
unknown results stop/fence and retain charges; parsed history/clock/deadlines
cannot manufacture close or dispatch. Actual300 cycles,17 App cycles, physical
and FULL failure edges, alias veto/deletion, replacement/restart and lost-caller
checks passed. Promote the complete chain together, preserving immutable Sent
history and conservative retained unknowns. This is not whole-app readiness.
