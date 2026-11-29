# ADR0022: negative capacity across named and retained upload resources

Status: root reviewed before isolated implementation, 2026-11-29. Base649fae1
contains ADR0021; its initial history gate is still running. Production stays
50428c4/App36 pending the complete Source lifecycle. No physical Source cleanup,
new receipt, dispatch/reader/absence authority, RPC/SDK fields or schema change.

## Required actual allocation boundary

Before automatically removing Sources, Core must refuse new local copies when
retained resources are no longer visible in the named filesystem inventory.
Independent DB and filesystem caps permit a mixed population to exceed their
union. Use a conservative negative rule: every active protected publication and
Source must match exactly one independently observed current named resource.
Any missing/damaged/unbound/mismatched original freezes all new copies, rather
than guessing a freed charge from absence or a Sent/phase/history label.

The actual Core StagePublisher owns a shared try-lock across every clone and
holds it, and the actual accounted reader/kernel scope, through its fresh scan,
bounded DB snapshot, exclusive file creation, actual input checks and protected
birth/Ready publication. Contention refuses without queueing another copy.
Existing actual copy cleanup and uncertainty behavior remains unchanged. All
production new upload creation routes already delegate to this publisher.

The independent fixed-depth private catalog walker measures actual byte metadata
and namespace/inode/fingerprint alongside the bounded manifest. It grants no
reader/cleanup or ownership proof. Current and retained catalog negatives must
remain represented with their original namespace and inode observations; moved,
absent or ambiguous historical private inodes veto capacity. Keep every old
negative until an actual separately verified close outcome settles it. Partial
walks, catalog races/active writers/poison/root changes and malformed metadata
refuse, never publish empty inventory. No caller-supplied list or bool is accepted.

Under one bounded DB read snapshot require exact original owner/birth/path,
canonical Source/publication lineage and actual namespace/byte fingerprint.
Current journals or retained uncertainty veto; Sources missing protected births
veto. Read bounded active records only (256 records/1MiB metadata ceilings remain),
not unbounded Sent/Ready history. If all active resources are independently
represented, fresh filesystem totals cover their union plus named legacy copies;
otherwise refuse new allocation. Enforce existing App limits at the authoritative
Core copy boundary:16 total slots,8GiB total,4GiB per original account directory,
and existing2GiB per-file limit. No metadata charge release is introduced.

## App observation and checks

Add only Core StagePublisher::check_capacity(&AccountStorageBinding,size:u64)
as an asynchronous bounded negative observation. It returns no reservation or
permit and cannot authorize a later copy. Hold the original binding in the real
counted job; release its descriptors/lease before returning. Actual copy repeats
all checks under its own serialization. Existing ingress pre-chooser and actual
chooser invocation check this through a fresh original binding and current
lifecycle gates, dropping it before an unbounded user dialog. Map refusal to the
existing capacity/conflict UX; preserve caption/draft and honest unknown outcomes.
No caller-vouched resource count, receipt, reconstructed Source or retry route.

Use actual isolated copies and genuine FS modifications: mixed registered+legacy
capacity, missing protected bytes with DB history retained, moved catalog negatives,
changed byte inode/owner/root, cold missing Sources, concurrent copies/cancelled
waiters, and unchanged Ready disposal300 cycles. Descriptor probes/callbacks may
pause or inject failures only, never return a fabricated successful resource
outcome. Full cloud checks/artifacts precede activation; no heavy local builds.

Before code, clarify metadata inode history: a replaced manifest inode remains a
catalog negative; it does not become a separate upload slot when the same exact
original namespace/stage remains independently named and charged. Never forget
that metadata inode. Missing/moved byte origins and ambiguous origins always
veto; a missing original stage also vetoes, including its old manifest negatives.
This does not solve later Source catalog settlement or free any old inode.

Gate46298243488 exposed two older regression assumptions. Preserve the four-job
reservation bound with one actual allocator and three real scoped FD readers;
fifth allocation still refuses before input checkpoint or a new stage. Input
Drop now probes /proc to require all actual output descriptors closed, verifies
its own outer accounting is still alive, then closes admission and preserves the
known Ready receipt. These align stricter serialization/input lifetime without
weakening no-allocation, real FD closure or known-commit checks.
