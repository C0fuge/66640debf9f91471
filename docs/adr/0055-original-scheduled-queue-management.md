# ADR0055: original scheduled queue management

Accepted by primary2026-12-01 on verifiedApp78/native71. CandidateApp82/native75;
API1.3/schema15 unchanged. Four existing native scheduled methods plus four typed
App/UI operations. Manage queues created in another Telegram client; scheduling
creation/send.schedule is deferred. No ordinary History/outbox ingestion or replay.
Pinned evidence/precise native mapping is recorded privately in
scheduled-batch-contract-20261201.md; public implementation uses the frozen schemas.

## Native scope and confirmation

scheduled.list uses GetScheduledHistory(peer,hash0), whole queue <=128 rows/1MiB,
no cursor/prefix, complete validation before projection; malformed/foreign/duplicate
or overflow refuses, not empty/truncated success. Full scheduled RPC provenance
sets is_scheduled=true and planned time; from_scheduled is not that provenance.
Writes accept one positive signed32 scheduled ID only. Exact scheduled preflight
uses GetScheduledMessages(peer,[id]), never ordinary get_messages/history. Preserve
marked -100 peer identity. Only ordinary outgoing plain text without rich entities,
media/grouping/forward/business/quick-reply/repeat/online-only state is writable;
other valid observations remain read-only. Never invent missing fields.

scheduled.edit uses EditMessage(peer,id,...,schedule_date=non-null concrete date).
At least one actual change. Null text/date means unchanged; entities without text
invalid. Plain text1..4096; unsupported formatting refuses. Text-only keeps exact
observed planned date. Reschedule-only preserves text. Whole-second UTC signed32,
exclude online sentinel2147483646 and require >=now+60s before native dispatch.
scheduled.delete uses DeleteScheduledMessages(peer,[id]); scheduled.send_now uses
SendScheduledMessages(peer,[id]). No native mutation retries or ordinary fallback.

Within one deadline: exact preflight, one mutation, <=one exact scheduled readback
when needed. Fresh full self + original Account/client/run/caps/peer checks surround
awaits. Original observations and actual task admission cannot move to another run.
Post-dispatch malformed/ambiguous/cancelled/unconfirmed outcomes are unknown with
retry_safe=false. Definite typed refusal remains refusal. Valid Updates alone is
not confirmed completion. Edit confirms exact scheduled requested result plus
unchanged untouched fields. Delete confirms matching queue removal/no sent mapping,
or valid acknowledgement plus exact scheduled readback absence (queue absence only).
Send-now needs matching same-peer UpdateDeleteScheduledMessages with aligned,
unique scheduled IDs/sent_messages association to positive real ID. Missing queue
row alone is not send confirmation. Never synthesize History or delivery receipts.

## Exact App contract

listScheduledMessages({thread}) -> EXACT4
{thread,items:ScheduledRow[],coverage:"complete",actionContext:string|null}.
Thread is existing ThreadKey, retained verbatim; native read is CHAT-WIDE, topicId
is UI origin only and grants no topic filtering. UI must label whole-chat scope.
ScheduledRow EXACT6: {scheduledId:string,scheduledAt:string|null,text:string|null,
mediaKind:string|null,unsupportedReason:"unsupportedMessage"|"unavailableTime"|null,
canManage:boolean}. Text is escaped display only; no rowKey/path/sent-ID guess.
Native whole validation first; App128 rows/128KiB whole response cap, no truncation.
Absent observed time/text remain null with controls disabled. Only fully proved
ordinary outgoing plain text with valid future planned time gets canManage=true.

editScheduledMessage({thread,selection,text:string|null,scheduleAt:string|null}),
deleteScheduledMessage({thread,selection}),
sendScheduledMessageNow({thread,selection}) -> null ONLY on confirmed native success.
Selection EXACT2 {scheduledId,actionContext}. Edit has both nullable fields REQUIRED,
nonempty actual change, text plain1..4096; caller cannot omit both or supply entities.
App scheduledAt/scheduleAt are canonical positive epoch-millisecond decimal strings;
whole-second values divide by1000 exactly. Native Timestamp stays RFC3339 through SDK.
Each transport adapter classifies these as writes: lost response is outcomeUnknown.

Reuse original-proof pattern: one view stores bounded full immutable rows; context
128 TOTAL, fixed5min/no live eviction/renewal, original owner/run/self/caps/thread/
source snapshot. Context is independent of History/sticker purposes. Exact row must
match admitted original view; same native numeric ID in History grants nothing.
Consume view BEFORE actual mutation; never restore on caller loss/refusal/unknown.
Native current exact preflight remains authoritative; no binding across native await.
One actual queue job/account plus shared4 metadata jobs; retained work owns slot until
settlement. Stop/reconnect/remove invalidates original proof, drains actual work by
existing lifecycle. Caller cancellation cannot release actual job early.
No durable ledger/outbox: no command/proof restoration or automatic replay after restart.
An explicit fresh list+selection may authorize a NEW deliberate action on currently
observed queue; disappearance cannot resolve previous unknown or imply delivery.

Native Message.sent_at is required: missing/invalid planned date therefore refuses
the entire native list, never a fabricated time. Valid unsupported dates/rows can
be projected read-only. Native Message.ext.telegram.scheduled_manageable is the
exact required strict eligibility boolean; App requires true plus original/self/
time checks for canManage, never guesses writability from a lossy Message DTO.
App does NOT reread scheduled.list before mutation (that would replace the original
snapshot). Only native GetScheduledMessages exact preflight compares original raw
observation. No new transport extension field or schema is introduced beyond the
existing extensible Message.ext object.

## Original observation replacement and server race

Native retains ONE bounded original list snapshot per account/run with exact peer;
new explicit list revokes/replaces that account snapshot, not an unbounded per-chat
map. App likewise invalidates all prior account queue contexts at list admission,
including same-thread refresh; one actual account lane excludes list/write overlap.
This explicit source replacement is revocation, never TTL renewal/live-cap eviction.
A failed replacement list leaves old authority revoked. Native consumes retained
snapshot before mutation and exact scheduled preflight must match its original raw
row/authority fields. App proof must still match that same issued row and source.
No external mutation/source can revive consumed or replaced authority.

Telegram has no compare-and-swap for this operation. Another client may change the
queue after preflight and before mutation; this race cannot be eliminated by local
proofs. Confirm only the exact observable outcome; no claim of server transaction
isolation or revision-conditional mutation is made. Do not retry to hide that race.

## UI and verification

Explicit Scheduled button -> chat-wide panel -> explicit Refresh -> selected row ->
edit text/date, Delete or Send now with explicit confirmation. No IO on mount/hover,
no poll/retry/resend, no mutation on refresh. Preserve all composer drafts/reply/
caption/unresolved intent identities. Source/account/thread A-B-A fences late reads
and writes; held actual promise remains busy until settlement. Unknown notice remains
honest; refresh is separate. RU/EN,375px/focus/Escape/keyboard; no scheduling creation.

Scheduled UpdateNewScheduledMessage/UpdateDeleteScheduledMessages must never enter
ordinary History.apply/messages.upsert/edited/deleted. Such updates revoke queue
observations only; ordinary real UpdateNewMessage after send remains independent.
Focused cloud checks: peer/-100, same numeric ID collision, complete queue bounds,
non-null schedule_date for both edit shapes, foreign/changed/missing preflight,
exact sent association and queue absence unknown, no repeat lost caller/restart,
original proof TTL/run/adoption, held actual jobs and stop, raw update exclusion,
explicit real UI keyboard/RU375 and preservation. No broad combinatorial audit.

## Legacy queue parity extension

Native now attests independent manage and edit eligibility with
`scheduled_manageable` and `scheduled_editable` in the existing Telegram ext.
App projects `canManage` for delete and send now, and `canEdit` for text or time
changes. Ordinary eligible attachments get the former. Eligible formatted text
and link previews get both. Historical plain rows keep their original fallback.
The original queue, exact scheduled ID, full preflight observation, write count
and distinct delete or send confirmations still bind each mutation.

An edit that only changes time preserves the observed text, formatting and
preview including suppression. A replacement submits plain text with Telegram's
automatic preview handling. The Native confirmation accepts only attributable
new preview URLs and the original untouched fields. An ambiguous postflight
returns unknown. App keeps scheduled entries out of ordinary History and outbox.
