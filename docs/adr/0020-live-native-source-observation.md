# ADR0020: current native source observations

Status: root reviewed before isolated implementation, 2026-11-29. Production
sources stay50428c4/App36. Ready candidate72887e5 is undergoing its final gate.
This scope changes no RPC, schema, SDK, public Rust API or physical cleanup route.

## Actual constructor and known metadata completion

Add one private nonserialized, non-Clone NativeSourceObservation. Only the actual
native Pending response observer can construct it: the original NativeProducer
is captured in prepare_dispatch, its LIVE initialize send.file.source_release
must be on_success, the actual correlated response must pass canonical message
validation, and its exact matching settlement must complete a known FULL commit.
The original producer is metadata only (host/managed.rs Instance contains a nonce
and PID, no Child/process/FD/Host/Core handle), so retaining that metadata creates
no Host/Pending cycle or original file reader. Timeout/no_wire/error callbacks
cannot construct observations; neither can DB positive/released labels, missing
pointers, process exit or caller flags/JSON.

Make private settle return its changes plus a descriptive matched-settlement
identity only when THIS actual observer's new exact settlement and Source pointer
readback match. Unchanged/unmatched/duplicate/failed transactions return no match.
That DB identity has no producer/read/FS/closure authority. The actual native
observer joins the known commit with its original promised producer and response,
then consumes the opaque observation into this Core's original OwnerBarriers.

## Registry and boundaries

Attach the original metadata-only OwnerBarriers target to Completion at actual
prepare. Existing timeout clones retain the same target/producer metadata but no
success factory. A target accepts an observation only for its actual live original
record: dispatched, exact Source ID, canonical StageIdentity/fingerprint, stable
client/account/plugin/birth and original logical owner. Store at most one, within
the existing256-record budget. Duplicates never replace original evidence. A
stopped/foreign/mismatched/missing record refuses conservatively. Native-observed
records remain dispatched/in-use; they cannot be selected or published again.

This is an actual current response observation only. All Source rows, attempts,
protected births, files, catalog negatives and charges stay retained. There is no
public lookup/factory, source reader, wire replay, IO permit, retirement request,
receipt compaction or quota release. Cold startup restores unknown negative
metadata only and cannot reconstruct an observation. Source FS reclamation needs
its separate reviewed canonical-reference/delivery-receipt/quota contract and
actual consuming FD-close operation.

## Required checks

Use actual synthetic native helpers and actual protected admitted copies. A
promised successful response plus known FULL settlement records exactly one live
observation while all bytes/rows/charges remain. An unpromised helper's success,
timeout/error/no_wire, rejected projection/owner/commit, fake positive SQL labels,
and cold restart do not mint it. Late valid response may add the original fact
once; duplicates/recreated owner cannot replace it. Interrupted callers/shutdown
retain actual owned metadata work and cannot manufacture reader closure. Full
cloud gates and exact artifacts still precede integration.
