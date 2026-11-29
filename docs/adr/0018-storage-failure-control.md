# ADR0018: stop visibly when a Ready window cannot durably preserve uncertainty

Status: root reviewed for isolated implementation, 2026-11-29. Physical Ready
retirement is still unactivated. No RPC/SDK operation or DB migration is added.

A pending Ready journal fences ordinary path-bearing writes. Known negative
handoff (ADR0017) can preserve uncertainty and release that live window. If its
FULL connection/commit is unavailable or ambiguous, actual work must stop; neither
silently dropping events nor keeping a writer parked forever is acceptable.

The actual existing issuer-bound ExclusiveProof checks a failed DB transaction
for a possibly live Ready journal/active ambiguous FULL transaction. This is a
negative failure selector only, not absence/closure/FS permission. No NORMAL
transaction can substitute for durability. A read-only normal connection probe
may only decide to stop conservatively; it never completes a file operation.
If the critical state may persist, latch the same actual Core storage-failure
signal. The real worker still owns its queue/FDs and releases them before waiting
for any Host/metadata drain. A domain refusal with an unexpected still-live
fence is also an unsuccessful window; it never silently resumes normal ingest.
The actual failure signal itself is not a claim of retention or closure.

Core owns a separate cancellable idle watcher and retains its genuine directory
lifetime through any actual failure-triggered Host shutdown. It closes fresh
service admission, emits a StorageUnavailable control change and stops helpers;
it does not release historical Sources or manufacture success. Normal explicit
shutdown joins that same watcher, including loss of a join waiter; ordinary Drop
only requests its idle stop, never claims drain.

Actual accepted ingest callbacks recheck failure after queue admission before
executing. Actual owned event delivery returns an error under this failure,
including the existing closed-owner branch; a storage rejection cannot become a
success ACK. Normal late-event revocation semantics are unchanged when there is
no storage failure. Existing native response observation and unknown/no-resend
rules stay. Unavailable storage is never claimed to have durably accepted data.

Root-reviewed additive App/CoreClient event: {kind:"storageUnavailable"}. App
rejects fresh operations once latched, re-emits this sticky control condition to
late subscribers, and the UI displays a persistent restart-required error view,
unmounting mutation controls. A reset/reconnect event does not clear that state
for the same client. No automatic file resend or draft clear is introduced.
CoreChange's persisted-data promise does not apply to this explicit control event.
These exact Rust/CoreClient/event changes are reviewed before editing; the36
existing operations and plugin API1.2 remain unchanged.

Required meaningful checks: actual real-Core FULL commit failure with a genuine
pending journal; real accepted blocking metadata/FD work, waiter loss, genuine
kernel retention and actual drain; actual queued event error rather than false
ACK; no callback after fault; normal close/root lifetime unchanged. Native and
browser decoders accept only the new exact kind. Browser UI preserves drafts,
blocks actions/resend after the error, remains failed after reset, and renders
usefully on desktop/mobile. Full cloud gate and exact artifacts remain required;
this control is not physical cleanup activation or proof of recovery.

Late-listener refinement, root reviewed before editing: unavailable replies from
an actually faulted App also carry the optional exact reason:"storageUnavailable".
CoreFailure accepts only that literal paired with unavailable; arbitrary backend
messages/reasons remain sanitized. This is an additive failure field, not a new
operation or permission. The active snapshot failure callback (already protected
against stale/unmounted reads) latches the same UI state, covering a native window
which missed the one-time event. A stale old-client failure must not fault a new
client. Browser controls test both the live event and a fresh window's failed
initial inventory response.
