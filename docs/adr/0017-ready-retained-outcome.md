# ADR0017: retain an uncertain Ready operation without a live physical window

Status: root reviewed for isolated negative metadata foundation, 2026-11-29.
No runtime physical journal writer, unlink or successful retirement is activated.
Locked startup may now preserve pending journal identity only as uncertainty.
Schemas0005–0008 remain unchanged. No RPC/SDK operation is added.

## Problem and boundary

ADR0016 fences reference writes while ANY Ready journal exists. The actual owned
metadata queue now supports a genuine writer with a FULL slot reserved before
waiting, and reader exclusion is being verified separately. A filesystem failure
must stop further physical work and preserve uncertainty. Leaving a live journal
forever would reject ordinary path-bearing events after releasing that writer;
holding a writer forever would deadlock service shutdown. A failed operation is
not a successfully retired file and must never earn a compact success receipt,
Source admission, reader closure, namespace reuse, or released quota/catalog.

## Reviewed metadata handoff

Append migration0009 with managed_ready_retained, an immutable negative record of
one exact unadmitted birth and one exact journal nonce. It retains all original
identity metadata, original timestamps and last *known* journal phase, plus the
time the operation was retained. Last phase is descriptive; even stage_absent in
this table is NOT physical absence or closure evidence.

Insert requires exact current journal identity/phase and original publication
lineage. An actual future worker may atomically insert this record and delete
that same journal in one known FULL transaction after stopping all further FS
work. The real writer remains held until all its actual descriptors close.
Schema0008 remains unchanged: a journal still fences globally, including while a
retained row coexists with it. Removing the matching live journal after durable
negative handoff allows unrelated reference extraction again. No caller callback,
phase, path list or return value may substitute for actual worker ownership.

The retained record permanently vetoes the same stage/client/path being used for
Source creation, publication linkage/reuse, another Ready journal or a successful
Ready receipt. It cannot be updated. Deletion while its actual account still
exists is forbidden; deleting an account's metadata may cascade both records,
which is not permission to delete its files. Existing account removal still
refuses outstanding managed publications. No success receipt or resource-pruning
operation follows from retained metadata.

Core restores bounded exact-owner retained identities only as negative barriers,
like existing unknown historical Sources. Generic file inputs remain disabled in
that Core while any such history exists; exact retained namespace removal and
reuse remain denied. No file/Source is reopened, replayed, resumed or resent from
this record. Existing pending journals still veto ordinary startup before Host.
Malformed/foreign/oversized/inconsistent retained metadata refuses startup.

## Actual runtime still required before activation

An active worker must freeze supported writers/readers, verify complete current
references/aliases, original Ready bytes and eligible catalog origins, then earn
each real durable/FS/FD-close edge. Success alone may compact and free exact
resources. On an FS error, actual work stops; a known FULL negative handoff may
release the real queue only after actual FD closure. If handoff commit/reply is
unknown, do not perform later FS work or infer that the fence was removed; exact
bounded FULL readback/negative reconciliation and a reviewed storage-failure
shutdown path remain required. Neither silently dropping incoming events nor
parking a writer indefinitely is acceptable. Hardware/DB write failure cannot be
reported as accepted durable ingest. This migration does not implement that path.

Actual App startup supplies its genuine directory lock through Linux
CoreConfig.directory_lock before Core opens its DB. Core binds that real object
to its actual catalog issuer; its owned DB worker retains the lock even in an
unreceived DB result. Before Host it uses the actual WAL/FULL connection to retain
at most256 pending identities/1MiB with exact birth/owner/nonce/phase readback,
then independently restores negative barriers. A previous matching retained row
is idempotent negative reconciliation. Kernel/root checks surround the DB-only
transaction. No payload is opened/modified and no charge is freed. Without that
genuine configured owner, the prior pending-journal startup veto remains.
Unavailable FULL durability, malformed lineage or root mismatch refuses startup;
there is no NORMAL fallback or automatic continuation of unlink. Retained rows
cannot resume physical work.

## Meaningful gates

Actual isolated SQLite: exact lineage only; wrong owner/nonce/path/phase refuses;
all four known phases may be retained with no positive permission; journal plus
retained row still fences; atomic handoff allows unrelated path/ambiguous writes
while original Source/link/journal/receipt/rebirth remains denied; rollback keeps
original fence; updates/deletion cannot forget uncertainty; account cascade;
upgrade/reapply/reopen and failed whole migration preserve prior data/version.
Core: valid retained history restores only negative barriers without file/wire
activity, malformed history fails before Host, no copy/admission/replay permission.
All existing tests, cloud verification and exact artifacts remain mandatory.
