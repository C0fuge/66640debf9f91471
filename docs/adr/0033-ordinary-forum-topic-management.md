# ADR 0033: bounded ordinary forum topic management

Status: primary review accepted for isolated implementation, 2026-11-30.
Promotion requires complete verification of the preceding App46 batch; a shared
full gate on the exact combined source may satisfy dependent verification.
Adds exactly THREE App operations, total49. No database migration, plugin/SDK
schema expansion, native topic deletion or forum conversion is proposed.

## User scenario and exact App wire

Finish: explicitly load ordinary Telegram forum topics from the messenger,
create a titled topic with a real fallback color, open it, rename/close/reopen
and pin/unpin it; General also has standalone hide/unhide. Cached/offline topic
browsing and selection retain their current behavior. No implicit sending,
navigation or composer changes follow creation.

```ts
type TopicPatch = { title: string } | { closed: boolean } | { hidden: boolean };

createChatTopic(params: {
  thread: ThreadKey; // required topicId:null, whole cached forum parent
  title: string;
  iconColor: number; // REQUIRED integer, one of the six native RGB values
  actionContext: string;
}): Promise<TopicSummary>;

editChatTopic(params: {
  thread: ThreadKey; // required non-null actual topicId, including General "1"
  patch: TopicPatch; // EXACTLY one field, no null/extra/empty/mixed patch
  actionContext: string;
}): Promise<TopicSummary>;

pinChatTopic(params: {
  thread: ThreadKey; // required non-null actual topicId
  pinned: boolean;
  actionContext: string;
}): Promise<TopicSummary>;
```

Every object rejects unknown fields and wrong/null types. Thread account/chat IDs
retain existing nonempty256-byte rules, topic IDs are canonical positive signed
32-bit decimal strings, never local IDs or JS numeric IDs. `actionContext` is a
required nonempty opaque string at most4096 UTF-8 bytes, never a DB key or a
caller-vouched owner. Titles are nonblank valid Unicode and at most128 UTF-8
bytes; preserve their literal submitted value. The UI measures bytes, not JS
string length, and does not translate names. Create requires numeric RGB exactly
one of6FB9F0,FFD67E,CB86DB,8EEE98,FF93B2,FB6F5F (hex here for readability).
Edit has no color/icon field. `hidden` is legal only for General id1; it cannot
be mixed with `closed`/title. Closed and pin are exact booleans, including false.

Success returns the existing14-field safe TopicSummary for the actual resulting
topic after canonical observed metadata has been guardedly materialized. Require
exact account/chat/topic identity and represent counters/timestamps as their
existing full-width decimal strings. No fake Topic with default counters, no
preview/rowKey/ownerContext/permission data, no new actionContext in the reply.
Read merging retains its existing unknown/unchanged nullable-field semantics;
this success is not a generic known-clear/custom-icon snapshot claim.

## One-use original page context

Add only optional `actionContext?:string|null` to the existing outer TopicPage
App response; native responses explicitly emit string|null. Old fixtures may
omit it and continue browsing; the new management UI requires a valid string.
Cache/offline results emit null. Only an actual successful original-run remote
page may issue proof, after its real original-owner materialization transaction.

Private context records: unguessable128-bit token, original Accounts observation,
whole-parent row ID/birth/kind/forum identity, exactly issued topic row IDs/births
and topic IDs, original running-account token and capability Arc identity,
absolute monotonic five-minute expiry. At most128 records; each page retains at
most its existing100 issued topic identities (UI uses32). No DB snapshot, lease,
DirectoryLifetime, Host handle, read receipt or IO grant is stored. It is stale
selection fencing, not a permission certificate. Create binds the parent; edit/
pin require their target to have been issued by that exact context's page.

Prune expired/revoked/stopped entries. No eviction of live proof to admit another
mutation. Context capacity must not disable ordinary browsing: return null proof
when issuance is unavailable and disable management for that page honestly.
Before actual admission validate scope/patch; a busy non-admission does not
consume proof. After acquiring the actual global/per-forum slot, atomically
resolve and consume the matching token before its first await/possible write.
All operations are one-shot, including confirmed no-ops or later failure.
Another action needs explicit remote Reload and its new proof. A pagination token
or normal History reply context must never substitute for actionContext.

Resolve the stored owner directly; do not recapture current account by ID for an
old token. Recheck original parent/topic, owner, run, caps and actual storage
failure before native work and inside the final transaction/projection. An
equal-birth recreated account, replacement parent/topic or new run cannot adopt
the old operation. Hold genuine storage bindings only across actual DB work,
never the native network wait.

## Frozen plugin methods and native behavior

Implement only existing topics.create/topics.edit under topics.manage, and
topics.pin under topics.pin; topics remains the separate list capability. All
registry deadlines are60s. Locked Telethon1.46.0/layer233 native constructors:
messages.CreateForumTopicRequest#2f98c3d5,
EditForumTopicRequest#cecc1134, UpdatePinnedForumTopicRequest#175df251.
Frozen return types stay TopicsCreateResult{topic:Topic}, Empty, Empty.

Use exact canonical peer + fresh full Channel preflight: ordinary megagroup/forum,
not min/broadcast/monoforum/left. Basic groups, bot/private forums and saved/direct
subdialogs remain explicit unsupported scope. Edit/pin require a bounded
GetForumTopicsByID#af0a4a08 observation of the exact full topic, not foreign,
Deleted/short/title_missing. Verify original client/run after EVERY await. Resolve the canonical forum key
before nonwaiting write admission, then perform rights/target preflight while
holding that actual per-forum write slot through dispatch/post-read/ack; do not
reuse a preflight from before another admitted write.

Permissions are fresh native facts, not capabilities or cached canPost. Preserve
ordinary allowed CreateTopics behavior and own-topic my edit/close behavior;
creator/manage_topics permits management and pin. Pin_messages alone does not.
Account for default/individual restrictions and applicable exemptions honestly;
uncertain preflight cannot manufacture permission. Server rejection is final.
General can be renamed/closed/reopened/hidden/unhidden/pinned when permitted;
never create/delete General or invent a local pin order. Closed and hidden are
standalone native edits. Apply actually observed coupled flag changes, not guesses.

Create uses ONE explicit native random_id for ONE held call. Require unique
UpdateMessageID correlation to that random_id and the exact-channel TopicCreate
service-message identity; fetch that exact new topic as a full canonical native
observation. Do not synthesize Topic counters from a service message or search
by title/newest topic when correlation is absent. UpdatesTooLong, ambiguous or
missing identity, malformed/post-read failure yields unknown after dispatch.
The frozen create API has NO clientID: a second call may create a duplicate.
No automatic retry, restart replay, title deduplication, stable-ID reuse across
calls or retry_safe claim can be added under this frozen contract.

Edit/pin may acknowledge an already-matching fresh observation without a write.
After dispatch require valid native success and exact post-read confirmation of
the requested field, retaining observed flag side effects. TOPIC_NOT_MODIFIED
needs the same fresh verification; do not invent an unavailable typed exception
in the locked library. Native state may change concurrently after the snapshot;
do not imply a platform CAS or persistent permission guarantee.

Create can return its verified Topic for the App's guarded owned commit. Edit/
pin may emit exactly the verified topic through existing
topics_upsert(chat_id,[topic],complete=False,ack=True), then return Empty. Omit
draft/ext, never complete:true, and do not materialize service messages. The App
waits actual acknowledged canonical metadata and guards its final stored summary;
missing metadata confirmation after possible write is unknown, never optimism.
For edit/pin, successful original-run Empty is the frozen native attestation that
its mandatory canonical upsert acknowledgement settled, including a no-change
application. App then requires the actual guarded stored target and requested
fields to match. Do not infer ACK from a Change event, updated_at or invented
receipt: canonical no-ops need not emit changes. App does not claim independent
detection of a plugin that violates this success contract while cache already
matches; verified native tests must require ACK before Empty in every path.
Frozen Empty accepts any object and ignores unknown fields for compatibility.
The core currently emits {}; extensions (even an unknown accepted:false field)
are not a negative acknowledgement. Require an object result; actual RPC errors
or false/null/missing/list/scalar results fail. Do not tighten Empty's schema.
A missing/mismatching canonical target after possible dispatch remains unknown.
No optimistic edit/pin cache write or new Core receipt mechanism is authorized.

## Ownership, results and UI generations

Use the existing bounded App worker's FOUR actual jobs and one actual write per
whole forum, with no waiting per-forum write queue. Plugin work is likewise
bounded through actual settlement/deadline, not merely cancellation notification.
Admission and original directory ownership survive lost callers. Close refuses
new work and drains actual native/DB/projection work before Core teardown. No
receipt, typing, native draft sync, media IO, source cleanup or send-as side effect.

Predispatch malformed input -> invalid_request; absent stored scope -> not_found;
unsupported scope/capability/icon-reset -> unsupported; stale/consumed/expired/
foreign proof, changed scope or busy admission -> conflict; unavailable original
run -> unavailable; actual sticky storage failure -> unavailable with existing
storageUnavailable reason. Definite native refusal remains a definite editable
failure under existing App mapping. Internal preflight corruption never succeeds.
After a possible dispatch, cancellation, transport/timeout loss, changed original
run/owner, malformed acknowledgement, failed metadata confirmation or projection
becomes existing OutcomeUnknown (`code:unavailable,outcomeUnknown:true`), except
a native refusal that actually proves the single write was not applied. Never
classify a lost UI/IPC reply as safe to repeat. Further failures may coexist with
the actual storage-unavailable event; no subsequent mutation bypasses that fence.

Watch registration must settle before enabling management. Keep committed topic
data, form draft and submitted immutable action separate. A matching topics-cache
event may be this mutation's own acknowledged commit before its reply: mark list
order/proof stale but DO NOT invalidate that valid pending mutation response.
External cache changes still do not authorize adopting replacement DB identity;
the backend performs the final original-owner/target guard. Lifecycle/reset/
inventory/account, parent/thread and relevant picker source/filter/query changes,
dialog disposal or a superseding action invalidate the UI generation and discard
late replies. Preferences changes only relabel controls/notices. Never clear a
text/reply/ready-file caption, topic draft, selected parent/topic, upload or unknown
send because metadata/preferences changed. No automatic topic switch after create;
offer Open on the current matching successful result. After every mutation only
explicit remote Reload obtains fresh pagination/proof. Do not auto-load more or
replace the consumed context from a fresh owner after an unknown outcome.

Unknown creation keeps its title/color form and an honest “may have been created”
notice. Reload can show actual topics but cannot prove that a same-title topic is
this request or that absence means no creation. A later creation is a separate
explicit intention with duplicate-risk wording, not a Retry control. Complete
RU/EN, keyboard and mobile behavior belongs to this same user-facing batch.

## Deliberate icon boundary

Existing custom icons stay unchanged in this UI. Only creation's six native
fallback colors are selectable; existing color is immutable. General's icon is
special. No raw emoji-ID input or pretend picker is added. Frozen plugin optional
custom-ID parameters need honest validation; explicit reset is unsupported before
dispatch until a known-clear contract is separately accepted.

Frozen Topic absent/null means unchanged; generic topics.list cannot clear an old
cached custom icon from a native absent icon. Do not change global null merging,
emit Topic id0/ext as a hidden clear signal, or claim full icon synchronization.
The actual native icon catalog/picker and canonical known-clear/reset observation
remain an explicit parity gap, not an invisible part of “topic management done”.

## Required cloud checks

Native/SDK: real BinaryReader constructor/flags and exported fixture signatures;
UTF-8/six-color/strict-one-field/false-vs-omitted/General/icon-reset validation;
ordinary creator/admin/permitted member/my-topic distinctions and bot/mono/min/
foreign/deleted rejection before write; unique random-ID correlation, full-topic
post-read, no fabricated zero/defaults; already-matching/no-modified observation;
lost create reply never calls create again; cancellation/run loss/timeout/invalid
ack after dispatch -> unknown; actual four held jobs/fifth refusal/no forum queue;
acknowledged partial metadata with no draft/complete/receipt/service-message IO.

App: exact three strict wires and safe14-field summaries; real remote page proof
capture in the materialization transaction, cache/null compatibility,128/expiry/
one-shot and busy non-consumption; owner/equal-birth recreation and parent/topic/
run/caps replacement; held native/metadata/final-projection caller loss, stop and
cancelled shutdown/storage failure drain without premature directory reuse. No
positive account removal/shutdown race assumption or relaxed source safety.

UI/browser: watch pending/failure, no capability/proof/unsupported scope; complete
create→Open→rename→close→reopen→pin/unpin and General hide/unhide; own metadata
event before valid reply, other lifecycle/parent/query late refusal; lost create
notice/no Retry/title matching; explicit Reload for another proof; preserve all
thread/topic/composer/file/reply/recovery state across actions and preferences;
native byte bounds, six genuine colors, RU/EN, desktop/mobile/keyboard. Existing
offline/cache browsing remains verified. All heavy checks/builds remain Actions.
