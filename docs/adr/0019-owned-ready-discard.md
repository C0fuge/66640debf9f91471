# ADR0019: actual owned unadmitted Ready discard

Status: root reviewed for isolated implementation, 2026-11-29. Keep production
source50428c4 until the whole lifecycle/failure/browser gate passes. This ADR
reviews the concrete Rust/App routing below before code, not a cleanup permission.
No new RPC, plugin method, wire version or database migration.

## Entry, ownership and logical history

Add StagePublisher.discard_ready(&AccountStorageBinding, Manifest) returning a
nonserialized ReadyDiscard: Fresh(ClosedReadySelection), Historical or Retained.
ClosedReadySelection has private fields, no Clone/Deserialize/public constructor;
only this actual operation after real FD closure, known FULL compact receipt and
exact catalog settlement constructs it. Its consuming validate_original checks
actual Core issuer, original owner/manifest/path, then permits clearing exactly
that App selection's charge. It cannot open/delete/send another resource.
Historical is only exact retained logical stage/client/owner/path/hash status;
it grants no current namespace equality, FileClosed/Source/IO permission or charge
release. Retained means uncertainty with all charges/facts preserved. No phase,
parsed receipt, NotFound, cleared pointer or helper exit constructs Fresh.

The actual bounded Core worker retains the original Accounts binding captured
before metadata exclusion. Reserve its real FULL slot before the actual reference
writer. Read logical receipt/retained history first without opening a stage or
checking fresh quota; a stale logical replay never clears replacement resources.
Use the same actual queue/Core issuer, try actual bound reader exclusion before
opening this worker's verifier; Busy immediately releases rather than waiting on
one's own reader or an unclosable chooser. Original Core/root/generation/stop
checks remain before every newly started physical step.

## Independent preconditions

Independently verify original Ready bytes/hash/EOF/flock/owner/namespace against
the unlinked protected birth. Require no Source, claims, dispatch or canonical
client receipt. Current seven-consumer reference coverage must be complete,
not dirty and not blocked. One fixed bounded backfill step may run on the actual
reserved FULL connection outside another transaction; it is metadata only and
never bypasses coverage. If still incomplete, return Busy. Probe every indexed
reference in bounded pages using the existing genuine live O_PATH check under
the same held metadata writer, never stored outside labels as permissions.

Refresh the actual catalog with an unconditional genuine exclusion-backed read
scope. Prepare eligibility from the actual held verifier and metadata FD, not a
caller list: exact known original namespace/name origins for the original bytes
and manifest, correct stable Ready candidate; no conflicting/unattributed origin
for these objects, lost budget or additional unknown history for that stage.
Other unrelated unknown records remain. Begin real mutation accounting outside
FULL; do not take catalog/FS mutexes in DB-only callbacks.

## Concrete durable/physical edges

Known FULL exact intent precedes any change to the original files. All following
filesystem operations belong to the same actual worker, original FD set, genuine
kernel/root, reader exclusion, metadata writer and flock.

For this disposable-only Ready->Discarded transition, update the independently
bound existing0600 manifest inode through an identity-checked O_RDWR descriptor.
All actual readers/writers are excluded; the protected0400 byte inode is never
opened writable. Rewrite the same v1 JSON with Discarded, flush/fsync, sync its
directory, and independently read back/check the exact new metadata and original
byte identity before earning marked. This deliberately avoids allocating a new
manifest inode or forgetting unknown inode origins. A short write/crash can leave
an invalid manifest: the already-durable intent prevents admission/reuse, and
locked startup only retains UNKNOWN identity and partial files; it never repairs
or resumes unlink from a label. All other copy/claim publication stays atomic as
before. In-place metadata mutation is confined to this genuine excluded discard.

Actual original byte unlink + held-inode nlink0 + anchored absence + directory
sync earn bytes_absent. Actual metadata unlink, stage rmdir, parent sync and
independent original-name absence must follow. Check originals/late namespace
changes at every edge; never unlink a foreign replacement. Keep parent-only
anchors for final checks. Drop BOTH real manifest descriptors, original bytes,
stage directory and flock before a private consuming operation constructs its
opaque physical outcome. Old phase fields never produce that type.

Only after this actual outcome may FULL record stage_absent and compact the exact
immutable success receipt (SHA256 of original persisted identity JSON). Known
FULL completion plus the actual outcome permits removing ONLY its independently
matched catalog inode/origin/stage records and this exact App charge. Do not add
prune(keys); do not publish completeness by deletion. A genuine anchored refresh
earns future completeness after own mutation guard closes. Unknown/shared/orphan
or ambiguous unrelated records remain and budget-loss poison stays sticky.

## Failure and integration

Before any intent: refusal is no physical effect. After intent: stop further FS
work on any error, close the real descriptors and preserve original evidence/
charge. A known FULL exact negative handoff may retain the journal as UNKNOWN;
install the same in-process negative barriers before releasing the writer. Never
use a returned domain result as a FileClosed provider. Unknown commit/reply does
not advance FS; uncertain critical journals use ADR0018's visible fail-closed
control, release actual scopes before any Host/service drain wait, and cold
startup uses ADR0017's negative handoff only. No Source reverse/replay or automatic
file resend. Successful historical status alone never frees current resources.

Replace Job.discard's old Stage-first/raw256-row-census path with this actual Core
operation. Clear the App binding/charge only with the consuming exact Fresh token;
Retained/unknown preserve it, Historical does not clear it. Existing local FS
case helpers may remain test-only, never an alternate production discard route.

Required real tests: >256 sequential protected copies/fully retired selections
without retaining their known inodes/stages, alongside unchanged unknown negative
history; exact immutable replay with a same-name replacement preserved; all
reference/unknown/coverage/alias gates including >256 references; actual native
source/admission/discard races; every FS/FULL/FD-close edge and late replacement;
real caller loss and interrupted drains; pending/retained restart before Host;
no Source/read/wire grant from restored metadata; exact quota16/keys/text/caption
behavior and browser/mobile regressions. Test hooks may pause, move real names,
inject errors or lose replies, never supply successful close/absence facts.
Only full cloud verification, exact artifacts and independent source review can
make this candidate eligible for promotion. The full application remains pending.
