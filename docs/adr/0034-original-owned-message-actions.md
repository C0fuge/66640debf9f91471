# ADR 0034: original-owned ordinary message actions

Status: primary review accepted for isolated implementation, 2026-11-30.
Promotion requires complete preceding ADR0033 verification; a shared full gate
on the exact combined source may satisfy dependent checks. No runtime success is
claimed by this design.

## Concrete defect and unchanged scope

`ch-app/actions.rs::action_targets` reads an AccountRow, conversation and messages
in separate ordinary reads. `action_call` uses that row's plugin/account IDs but
retains neither an Accounts observation nor the original running token/capability
Arc. After its native await, `action_apply` calls unguarded ID-based effects:

- `Ingest::apply_edited` checks only the current plugin/account pairing and can
  upsert a returned message into a replacement same-ID account/chat.
- `apply_deleted` resolves the current account/chat IDs and can delete a
  replacement message selected by the old operation.
- `apply_pinned` resolves those IDs and can change a replacement message; a
  disappeared target currently becomes an ignored effect, still returning success.

Those App futures also own the per-thread guard directly. Losing their caller
can drop that guard before native settlement, and App shutdown does not explicitly
drain these ordinary action futures. Existing owned Host/event work is not a
substitute for owning the complete App request through its canonical local effect.

Migrate exactly existing `editText`, `deleteMessages`, `pinMessage`, `unpinMessage`.
Their request/response shapes, operation count49, frozen plugin methods and
native Telegram/MAX subsets remain unchanged. Return the same `value:null` after
canonical success. No new renderer owner proof, revision, retry key or capability.
No policy/time-window invention, new mutation, media edit or native permission
expansion. MAX already advertises `edit:true`; its observed-policy Saved Messages/
explicit-member-group subset is implemented, not a new feature to duplicate.

This fences one admitted backend request. The existing wire cannot establish the
owner of a renderer selection from before the request began; do not claim that
an account ID or old History row itself supplies that proof.

## Existing validation and convergence to preserve

Keep strict existing request decoding, nonempty bounded opaque IDs, no `local:`
message IDs, 1..100 unique delete IDs, nonblank edit text and existing UTF-16 entity
validation. Retain method/parameter capability gates from the actual registry:
edit plus `send.entities` for the supplied entities array, `delete.for_me` when
`revoke:false`, and exact pin/unpin capabilities. Do not bypass optional gates.

The exact ThreadKey remains the lock and selection scope. A whole-chat action
continues to require a stored null topic ID; it does not adopt a topic message.
Explicit topics must exist, be non-gone and match exactly. Closed topics remain
actionable; this is not a send/composer permission check. Reject sending/failed
local-delivery targets. Preserve edit's outgoing existing text-only restrictions
(no media/action/poll/location/contact/dice, deletion or scheduling), and pin/
unpin's refusal of deleted messages. Do not invent new App sender restrictions
for delete/revoke: native Telegram/MAX preflights remain authoritative.

Preserve each canonical effect:

| Native success | Local effect, under the new actual guarded writer |
| --- | --- |
| `messages.edit -> MessageResult` | Require one actual returned message and exact message/chat/topic identity; apply its observed ordinary-edit fields under the content fence below and existing content-version rules. Never synthesize requested text or `edited:true`. Do not add a universal edited flag requirement that would reject a legitimate platform no-op. |
| `messages.delete -> Empty` | Hard-delete the selected rows, including retained remote tombstones. Preserve cascades, changes and reference-index bookkeeping. No tombstone is manufactured by the local explicit-delete effect. |
| `messages.pin/messages.unpin -> Empty` | Change only the selected original message's local pin flag according to the confirmed intent, preserving existing change publication. Unpin is always addressed; no unpin-all path is introduced. |

Native events remain independent original-run metadata. They can arrive before
or after the native reply and need not produce a changed-row event for a no-op.
Do not wait for or invent a Core event receipt. Keep canonical edit/event order
convergence and one content-version entry rather than treating a legitimate
early edit/pin echo as a foreign row merely because its content changed.

### Same-row concurrent content, not only incarnation

`ingest/merge.rs::content_differs` considers only present text/entities/media;
`is_stale_edit` relies on edited_at. That timestamp is optional (MAX does not
supply one), so those existing checks alone cannot fence an old held response.
A same-row newer canonical text/entities update or delete is not permission to
roll back content merely because its row ID/birth still matches.

For an ordinary edit, retain captured original text/entities, edit markers,
nondeleted status and plain-text eligibility in the original snapshot. Build a
confirmed affected-field observation from the actual returned DTO, applying its
existing absent/unchanged semantics to that original (including None versus []
entities and optional edited/edited_at). This is computed from real observations,
not requested text, guessed timestamps or the current replacement content.
Inside the final write transaction require the current same-incarnation row to
be nondeleted and eligible, and its edit-affected projection to equal EITHER:

1. the captured original affected projection (the reply has not yet materialized);
2. the confirmed returned affected projection (a legitimate own early event
   already materialized it).

Otherwise return an ingest refusal, App OutcomeUnknown and no cache write.
An absent/tombstoned row always refuses edit/pin, even when text still matches.
A known newer edited_at or existing stale-edit classification must never be
forced backward; if the returned observation cannot establish the intended
confirmed state under existing timestamp rules, report unknown rather than
silently claiming an ignored effect was applied. An early matching edit must
produce no second content-version snapshot; read/reaction-only changes must not
cause a conflict or duplicate version. This is a local stale-result fence,
not a native CAS or a new total ordering for timestamp-free platform events.

Narrow the ordinary-edit DTO supplied to the existing merge/version machinery:
retain required validated identity/direction/sent_at, original exact topic and
actual text/entities/edited/edited_at observations. Preserve current unrelated
reactions/reactors/read_by/views/reply counts/pin/delivery/sender labels and other
non-edit metadata instead of replaying those fields from an older full snapshot.
No media replacement is authorized by this text-only path; do not import a new
media/action/poll/contact/location/dice from its result. Keep global Message merge
and independent native event behavior unchanged. This narrow projection is a
primary-review decision of this ADR, not an alteration of plugin contracts.

Pin/unpin only changes its confirmed pin field; require current pin state to be
captured original OR the requested acknowledged state (already applied echo),
and preserve concurrent text/entities/read/reaction state. Delete still removes
its exact selected original incarnation after native confirmation; it does not
rewrite text or synthesize a pre-delete content snapshot.

For delete only, a selected original message already absent at final apply is an
idempotent no-op after successful native Empty: a legitimate early delete event
may already have removed it. Absence is not a permission or dispatch proof.
Every present target must still match the captured original row identity, and
the original owner/chat/topic guards must hold for the entire batch. One replaced
present row refuses the whole local transaction; do not partially delete the rest.
Edit and pin/unpin must refuse an absent final target as unknown, without
recreating a message or claiming an ignored effect as success.

## Actual admission and original capture

Reuse `pinned::Service`'s shared FOUR actual jobs, tasks, stop and directory owner.
Add a small boxed ordinary-action Job, not a second unbounded worker or generic
action framework. Acquire the existing nonwaiting `App::action_lock(Thread)`
guard and move that owned guard into the admitted actual job. The same guard must
continue to serialize with existing polls/reactions/chat flags using that helper.
The request may wrap its actual OwnedMutexGuard in an Arc so both the worker and
its actual blocking callbacks retain that same guard; this is lifetime sharing,
not another lock, synthetic permit or stored authority. Global busy or per-thread busy returns conflict; no new queue. No lock or job is
released merely because the IPC caller disappeared.

After actual admission, before the first App target metadata lookup:

1. Capture one genuine `Accounts::storage_observation_for(accountId)`; that API
   atomically obtains owner/generation through its own bounded capture. Retain
   this observation, never replace it with a later account-ID lookup.
2. Capture the original plugin's capability Arc and account-run child token.
   Require enabled persisted ownership, running interval and all method/parameter
   capabilities. Stop, revoked owner or sticky Core storage failure refuses work.
3. Acquire a binding only for that observation. In one actual App SQLite read
   transaction capture the parent conversation row, optional topic row and all
   selected MessageRows. Keep the real binding and actual job/directory in that
   blocking callback through snapshot completion; release it before native RPC.
4. Retain exact parent row ID/birth/kind, optional topic row ID/birth/ID and each
   selected message row ID/birth/conversation/message/topic identity. Preserve
   captured native sent-time/direction/sender identity as invariants; do not use
   text equality or matching timestamps as replacement-owner proof. Unknown optional sender identity may be enriched without becoming a new row;
   preserve the current observed identity instead of replaying an older null.
   Recheck current semantic eligibility without treating mutable content, read counters,
   reactions or a legitimate native echo as a row incarnation change.

Repeat owner/run/capability/storage and captured target checks in a short actual
metadata snapshot immediately before the native call if any intervening await
occurred. The last synchronous check and call entry cannot provide a platform
CAS; do not claim they prevent another client from changing a native message.
Never hold a storage binding or SQLite transaction across the network await.

## Native await and outcomes

Construct exactly the existing typed native params. Use raw Host call ownership
so result decoding is explicitly after the possible-write boundary. Hold the
same actual future through original-run/service cancellation: cancel its child
token and await its real response/error/deadline, as existing owned topic work
does. Do not drop the Host waiter and count cancellation notification as drain.

Before call entry, malformed -> invalid; absent stored scope -> not_found;
unsupported registry gates -> unsupported; changed target/busy -> conflict;
revoked/unavailable run -> unavailable; genuine sticky storage failure -> existing
storageUnavailable. Exact known Host refusal before dispatch or definite native
refusal keeps the existing sanitized editable mapping. A native unknown-outcome
marker takes precedence over a superficially definite code.

After a call could write, timeout/cancel/transport loss, malformed response,
changed original run/caps/owner, missing/replaced target, storage or local-apply
failure returns existing OutcomeUnknown and account invalidation. No auto-retry,
replay or fresh-owner recovery. Decode required edit MessageResult and exact
scope before any local write. For Empty methods require an object (extension
fields retain existing frozen Empty compatibility); do not normalize null/false/
array/missing to success and preserve the same frozen object-extension compatibility for SDK event ACKs.

Native successful Empty attests its existing method's acknowledged operation;
this ADR does not retrofit topic-management's new post-read/metadata-ACK policy
onto legacy Telegram pin/delete or alter MAX's verified deletion confirmation.

## Narrow Core writer seam

Public legacy effects open their own `local_tx`; calling them inside another
transaction is incorrect. Add one domain-specific owned effect primitive, using
the same actual Core ingest writer and existing internal effect code:

```rust
pub struct MessageActionTarget {
    pub chat: ConversationRow,
    pub topic: Option<TopicRow>,
    pub messages: Vec<MessageRow>, // bounded original metadata, 1..=100
}
pub enum MessageActionEffect<'a> {
    Edited(&'a Message), // exactly one selected original row
    Deleted,           // exactly all selected IDs from target, no second ID list
    Pinned(bool),      // exactly one selected original row
}
pub fn apply_message_action_owned(
    &self,
    owner: &AccountStorageObservation,
    binding: &AccountStorageBinding,
    stop: &CancellationToken,
    target: &MessageActionTarget,
    effect: MessageActionEffect<'_>,
    check: impl Fn(&Connection) -> ingest::Result<()>,
) -> ingest::Result<Applied>;
```

These target structs are internal native metadata, not renderer-issued authority
or physical/file proofs. The binding is genuine and `binding.observation()` must
equal the supplied original observation. Its actual guard lives in the Core
callback. Do not acquire or retain a different owner to make a stale check pass.

Use ONE real write transaction. Before any effect: check original observation,
binding revocation, enabled persisted plugin/account/birth, exact non-gone parent
and topic incarnation/kind/scope, bounded unique selected IDs and all present
message incarnations/eligibility and the affected-field concurrency fence.
Validate the returned edit DTO's exact scope again inside this writer. Invoke `check(conn)` before effect and immediately
before commit for service stop, original run/capability Arc, full parameter gates
and actual `core.storage_failed()`. Recheck owner/binding/parent/topic and the
effect's postcondition before commit (deleted rows must be absent; edit/pin
must retain the original selected incarnation). Any refusal rolls back the whole
effect and changes. Never use `Service::read`/a read transaction as a writer.

Keep `ingest::Result<Applied>`: generation/identity/callback refusals use existing
IngestError/invalid-storage errors with fixed internal diagnostics; ordinary SQL
errors keep their real source. No new frozen error schema is needed. This helper
is called only after possible native write, so every error maps to OutcomeUnknown
at the App boundary; predispatch typed errors are determined by the App snapshot.
The callback checks control state; it does not certify native/physical settlement.

The actual Core closure owns the reacquired original binding, actual App Life,
directory and per-thread guard until transaction completion. After success publish
the committed Applied normally through `publish_local("message-actions", ...)`,
then repeat original run/owner/caps/storage control checks before returning null.
A failure at that final check is unknown even if canonical metadata committed.

Existing polls/reactions/chat-flags still call legacy helpers and are explicit
separate ownership work. Keep their signatures/locking intact in this slice;
do not claim migrating four methods hardens every `actions.rs` helper consumer.

## Close and required cloud evidence

Close the shared service under its existing admission/task lock before teardown;
its actual task list and four permits drain before Core shutdown. Keep actual
native, metadata and post-projection work plus the per-thread guard after caller
loss, after a cancelled shutdown waiter and after a storage-failure signal. An
Accounts removal may revoke a job but waits its genuine active DB binding; do not
race a positive deletion proof with independent Core shutdown in tests.

Required tests, using isolated synthetic peers and actual SQLite/Host paths:

- All existing four-action wires, gates, closed-topic and exact null/topic scope,
  incoming local delete/revoke policy, literal entities and null success remain.
- Delayed edit/delete/pin/unpin replies after same-ID/equal-birth account, parent,
  topic or message replacement cannot affect replacement rows; predispatch stale
  work makes zero native writes, postdispatch work is unknown.
- Original run/capability replacement and real storage fault before dispatch and
  during canonical apply never adopt fresh context. No fake physical fault proof.
- Four actual held jobs/fifth refusal; lost caller retains actual thread guard
  against another ordinary action and existing poll/reaction/chat-flag callers.
- Actual native peer ignores cancellation until explicit release; actual blocking
  metadata/projection guard and cancelled shutdown waiter retain directory/drain.
  All synchronous test checkpoints release on test-owner Drop.
- An old held edit after a newer same-row canonical text/entities update or
  deletion returns unknown and leaves that update/absence and versions untouched,
  including timestamp-free MAX-style messages. Its own early matching edit event
  converges with one version; unrelated read/reaction changes survive without
  conflict or snapshot duplication. Pin/unpin never replays unrelated content.
- Early/late edit and pin echoes converge without duplicate content versions;
  early delete tombstone or hard disappearance converges to hard absence, while
  same-ID replacement in any selected row rolls back the complete local batch.
- Malformed/non-object Empty, missing/foreign edit MessageResult, unknown native
  error markers and actual SQLite-trigger write failure never produce success or
  a second native call. No stub conversation/message is created on late replies.
- No history cursor/gap/draft/outbox/media/source/receipt/typing changes except
  existing canonical message-effect cascades and reference-index consequences.

This accepted design permits isolated implementation and source review. Required
runtime/build/test checks remain in the combined cloud gate; no local heavy work,
actual account/session/data operations or source cleanup is authorized.
