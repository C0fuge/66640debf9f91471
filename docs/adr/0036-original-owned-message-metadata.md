# ADR 0036: Original-owned poll and reaction metadata

Status: Accepted by primary review, 2026-11-30.

2026-11-30. Source `/CH-wt/message-actions-owned` baseline7ca7754;
inspected at60f09f6, with no diff in the relevant App/Core files between them.
No code, accounts, sessions, backend imports, native clients, runtime, tests,
dependencies, builds or push. ADR0034 hardens four ordinary actions, not these.

## Concrete remaining defects

**Polls — `crates/ch-app/src/polls.rs:9-62`.** All three methods still retain only
the legacy AccountRow plus MessageRows from separate `action_targets` reads.
The Host call and thread guard belong to the IPC caller; no shared actual-job
admission or full App drain owns them. A dropped caller can release the shared
thread lock before the native operation settles. Refresh and vote/close then call
ID-based `Ingest::apply_edited`, which may upsert into a replacement owner/chat/
message. There is no original run/capability Arc/binding check in that writer.
Even a null OptionalMessageResult returns success without a post-RPC owner/run
check. Projection rereads the numeric conversation/message after the write with
no original-owner snapshot. Full Message merging can replay older text/entities,
reaction/read metadata while intending only to observe a poll.

**Reactions — `crates/ch-app/src/reactions.rs:34-95,120-145,150-234`.** Existing
detached work already retains a four-slot permit/thread guard after normal caller
loss; do not incorrectly describe it as entirely caller-owned. The remaining gaps:

- Target stores AccountRow, conversation row ID and message row ID, without real
  Accounts observation, original run/capability Arc or parent/topic/message births.
  `caps()` accepts the *current* running interval. A stop/start on the same live
  plugin connection can reuse an old reaction context within its60-second TTL;
  no SQL row-ID reuse is needed. Event-pump invalidation is not a storage/run fence.
- Every Set/Who first recaptures an ID-based current target before resolving the
  stored context. Context matching compares scope/row/plugin IDs, not the original
  owner/run; old proof must instead resolve its stored original observation.
- `check()` takes the DB mutex separately for target validation and reaction
  baseline. Those are not one SQLite snapshot. `apply()` performs `checked` before
  calling the legacy helper's separate transaction, then full Message merge and
  baseline query, without real original binding or repeated control checks inside
  the canonical transaction. A newer unrelated text or reaction set can be replayed.
- Set's missing-message branch returns `snapshot:null` without final ownership/run
  fencing. Who's cached receipts and fresh page completion also need that original
  fence, even though they do not write canonical cache.
- Actual metadata capture precedes task publication. Admission/close/task tracking
  are not one gate. `drain()` runs after Core shutdown, uses a two-second timeout
  and aborts tasks. A plain `projection::blocking` check can outlive the aborted
  worker while retaining only dbArc/metadata, not its directory/binding/thread
  ownership. The quarantine path is not proof that such blocking work drained.

Legacy `actions.rs::action_call` and `reactions.rs::definite` also ignore native
unknown-outcome markers when the error code appears definite. Use ADR0034's
marker-first classification for this batch, not a broad unrelated helper rewrite.

## Smallest useful batch: the same six operations, count49

Keep `votePoll`, `closePoll`, `refreshPoll`, `refreshMessageReactions`,
`setMessageReactions`, `listMessageReactors` with their exact existing parameters
and results (`PollResult`, ReactionContext, nullable snapshot, reactor page).
No plugin/SDK/schema, native method, paid mutation, permissions or UI feature change.

Move actual work onto `pinned::Service`'s shared FOUR owned jobs, with boxed
poll/reaction intents and the same Arc-owned `action_lock` guard used by ADR0034.
Admission/task publication/close must use that service's one real gate. Retain its
actual Life/directory and real thread guard through Host response/deadline, actual
metadata and projection; cancel then await the same Host future, never abort to
claim drain. Complete shared drain before Core teardown. Reactions Service keeps
only bounded context/page metadata and invalidation; retire its separate worker
pool/task/quarantine authority when all three reaction paths have migrated.

New Poll/Reaction Refresh captures original Accounts observation before App target
metadata, plus original run/caps, exact conversation/topic/message identity and
eligibility in one bound snapshot. Set/Who resolves its existing private context
*after actual admission*, obtaining that stored original owner/run/caps/target,
then reacquires only its genuine binding. No fresh-account substitution. Proofs
retain no binding, Life, DirectoryLifetime or Host handles. Busy non-admission does
not consume proof. Existing Set one-shot behavior, Who replay receipts and limits
remain:64 contexts,60-second TTL,128 pages,32 native rows/page,8 attempts/256 rows,
128KiB result budget, literal names/IDs and full-width decimal counters.

Preserve existing poll gates: chosen/quiz unknown remains unknown, closed and
forwarded/outgoing close restrictions, exact option membership/duplicates/multiple
limits, empty vote only where already supported, messages.get capability plus
method/parameter capabilities. Preserve ordinary reaction keys, duplicate/size/
policy/handshake bounds, unknown selection refusal and explicit full-set consent.
Do not use `apply_reactions_set`'s requested-key count adjustment fallback.

Keep existing nullable-message/null-poll/null-reactions semantics: missing actual
observation returns null and preserves cache, never requested-state optimism.
But EVERY null branch still checks original owner/run/caps/storage and target in
actual final bound metadata before success. Mutating stale/failure is unknown;
read-only Refresh/Who stale/failure is an ordinary read error, never a fake write.
An absent native topic may inherit only the captured exact stored topic, as current
poll/reaction contracts allow; an explicit foreign topic must fail. Do not widen
whole-chat selection or infer a new topic from renderer input.

## Narrow canonical Core seam

Reuse ADR0034 `MessageActionTarget` for ONE captured metadata target; do not reuse
its Edited effect, whose eligibility intentionally excludes polls and whose full
purpose is ordinary text editing. Proposed domain-specific sibling:

```rust
pub struct MessageMetadataTarget {
    pub message: MessageActionTarget,
    pub reactions: Option<Vec<ReactionRow>>,
}
pub enum MessageMetadataEffect<'a> {
    Poll(&'a Poll),
    Reactions(&'a [Reaction]),
}
pub struct MessageMetadataApplied {
    pub applied: Applied,
    pub message: MessageRow,
    pub reactions: Option<Vec<ReactionRow>>,
}
pub fn apply_message_metadata_owned(
    &self, owner: &AccountStorageObservation, binding: &AccountStorageBinding,
    stop: &CancellationToken, target: &MessageMetadataTarget,
    effect: MessageMetadataEffect<'_>,
    check: impl Fn(&Connection) -> ingest::Result<()>,
) -> ingest::Result<MessageMetadataApplied>;
```

`target.message` contains exactly one actual original row. Poll uses `reactions:None`
and does not acquire a new reaction-overflow restriction. Reactions use `Some` of
the genuine same-bound-snapshot baseline, at most128 rows. Core returns `None` for
Poll and the actual bounded post-state `Some` only for Reactions. Add documented
`ch_db::list_reactions_bounded(conn,row,limit)` with SQL LIMIT before collection;
callers request129 and refuse overflow. The actual writer performs that bounded
read before the existing set helper, so its internal read cannot exceed128.

Canonical comparison preserves existing storage exactly: sort by canonical key,
compare key_json/count/mine/my_count and ignore only display position. Native u64
count/my_count map with the existing `as i64` storage representation; None is not
Some(0), and false is explicit. Do not use `ReactionRow::to_dto`, which clamps
negative storage counters. Fresh visible snapshots retain the validated actual
native u64 values; cached unknown negative counts stay unknown. This batch changes
no counter storage schema and does not claim arbitrary negative cache values prove
native u64 observations. Duplicate/malformed keys or >128 actual observations fail.

Poll replaces only the actual reported full Poll as existing `set_opt` semantics;
no synthesized chosen/vote/solution patch or unrelated Message fields. A known
captured or current enriched poll ID must match the actual reported identity.


This is the accepted bounded Core seam for this implementation batch. One real
writer transaction checks genuine binding/observation, exact original owner and
parent/topic/message incarnations/eligibility before effect and before commit.
Actual callback fences original run/capability Arc, every required gate, stop and
sticky storage failure. Write ONLY the observed poll or full genuine reaction
set (including paid metadata retained in cache, never a paid write). Preserve
current text/entities/media/edit history/labels/read/pin and other unrelated data.
No nested `local_tx`, no read transaction used as writer, no conversation/message
stub creation. Publish only committed Applied. Project poll/actual stored reaction
baseline within the SAME guarded transaction instead of a later unbound DB read.
Return that typed actual snapshot; App performs its existing pure safe projection
and final original control check. Bound reaction SQL before collecting (limit129
and refuse overflow of the existing128-reaction observation budget), rather than
loading arbitrary DB rows then truncating. Add only that narrow ch-db query if
needed. Null observations use a bound read with the same identity/control checks,
no write.

For the affected metadata require current snapshot == captured original OR the
actual returned confirmed snapshot; otherwise fail without overwriting a newer
third observation. This permits a matching own early event. Poll identity must
match any known captured/enriched current ID; unknown cannot be invented. Poll
is replaced only when actually reported; absent means unchanged. Reactions compare
the full canonical reaction set, not only UI-filtered ordinary selected keys.
Unrelated read/reaction-vs-poll updates must not cause conflict or be rolled back.
No platform CAS, total ordering of timestamp-free updates or fabricated epoch.

## Required meaningful cloud regressions

Real delayed Host + SQLite/ingest paths: all six methods against equal-birth owner,
parent/topic/message replacement; old reaction context after same-connection
stop/start; original caps replacement; null replies after lifecycle loss; caller
loss/four actual jobs/fifth busy and cross-feature lock; actual native peer ignoring
cancel; actual blocking metadata/projection drain and cancelled shutdown waiter.
Release-on-drop gates, genuine bindings and no positive removal/shutdown race.

Early matching poll/reaction events converge; later third affected snapshots stay
untouched; unrelated text/entities/read/labels/pin survive; no content versions
for metadata-only changes. Preserve nullable observations, quiz privacy, paid
read metadata, unknown selection, original Set/Who budgets and exact page replay.
Real SQL-trigger failure rolls back whole effect/projection and mutation is unknown;
do not fake a physical storage-failure certificate. No retry/receipt/typing/draft/
history cursor/gap/outbox/media changes. Existing UI/browser flows stay unchanged.

## Chat flags: separate, not claimed hardened

`chat_flags.rs::Target` already captures original run and capability Arc, owner
birth and exact conversation ID/birth/kind; tasks are owned and drain awaits them.
This is stronger than current polls/reactions. Remaining work is distinct: original
Accounts observation/binding is absent; initial App reads precede owned task
publication; `apply_observed_chat_flags` fences only account/row timestamps and a
single cancellation check at transaction entry, not repeated run/caps/storage at
commit; an old refresh can overwrite a newer same-row flag observation. Draining
that service after Core teardown is also the wrong order for future canonical work.
Its mutation currently does not optimistically patch cache after Empty; preserve
that boundary. Keep this outside the six-operation batch and do not describe
ADR0034 or this proposal as hardening all legacy message effects.
