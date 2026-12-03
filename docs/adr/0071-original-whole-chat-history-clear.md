# ADR0071: original-account explicit whole-chat history clearing

Accepted 2026-12-03 after root review and CLR-001/CLR-002 closure; staged
implementation and independent source/runtime acceptance remain required. Based on
verified main `1dacd118b8b7e8f1bb1896ab7c32f6bce9d67fa0` after ADR0070
(App123/nativeTelegram100 of127, API1.10/database-schema15,
Verify47039769266). Continuous application work was explicitly resumed. This
checkpoint changes documentation only; those counts and readiness stay unchanged.
It authorizes no real-account deletion, account access, deployment or publication.

Offer one destructive action: clear the original account's history in one
existing **whole ordinary human private chat or active basic group**, for that
account only, through the latest message observed in a separate human review.
Messages arriving after that point survive. Clearing is irreversible through
Contact Hub. Exclude everyone/revoke, self/Saved Messages, bots/support/service
peers, secret chats, all Channel peers (including supergroups/forums/broadcasts),
topics, migrations and unsupported/ambiguous targets. MAX stays unsupported.
This is a finite useful subset of the frozen method, not a platform-wide claim.

## Evidence and semantic boundaries

Pinned Telethon1.46.0/layer233 TL and generated receive/request source establish:

```text
messages.deleteHistory#b08f922a flags:# just_clear:flags.0?true
  revoke:flags.1?true peer:InputPeer max_id:int
  min_date:flags.2?int max_date:flags.3?int -> messages.AffectedHistory
messages.affectedHistory#b45c69d1 pts:int pts_count:int offset:int
channels.deleteHistory#9baa9647 flags:# for_everyone:flags.0?true
  channel:InputChannel max_id:int -> Updates
```

The official [messages method](https://core.telegram.org/method/messages.deleteHistory)
defines self-only `just_clear`, everyone `revoke`, and a maximum message ID;
only user accounts can call it. The [channel method](https://core.telegram.org/method/channels.deleteHistory)
describes supergroup clearing, an upper ID and separate `for_everyone` flag.
These are different requests, not interchangeable peer adapters. The
[affected-history constructor](https://core.telegram.org/constructor/messages.affectedHistory)
requires continued processing for positive offset; the offset decreases as work
proceeds. DeleteHistory has no offset argument: repeat the same original request,
not `max_id=offset`. A zero-offset reply settles this requested server operation;
it does not attest physical erasure, every device's view or permanent emptiness.

First-party Desktop at immutable
[`41e6b6d632b206daf50cb6708b45b8728df8dc49`](https://github.com/telegramdesktop/tdesktop/tree/41e6b6d632b206daf50cb6708b45b8728df8dc49)
provides the concrete current-client distinctions:

| Peer | Observed Desktop behavior; this proposal |
| --- | --- |
| Ordinary private user | `clearHistory` sets justClear; non-Channel branch sends messages.DeleteHistory and handles positive offsets. A separate checkbox can enable revoke subject to current configuration/peer classification. Implement self-only, not that checkbox. |
| Basic group | Same messages branch supports just-clear without leaving. Creator whole-conversation deletion has a separate DeleteChat path. Implement only active, joined, unmigrated basic-group self-clear. |
| Ordinary supergroup | Channel branch sends channels.DeleteHistory through an observed latest ID. Menu eligibility depends on membership, public status and delete rights; everyone permission is separate. Excluded in this batch. |
| Forum parent/topic | Parent clear is guarded by delete-message authority; topic menu is excluded from whole-chat clear. Separate deleteTopicHistory exists in layer233. Both excluded here; never turn a topic into a parent. |
| Broadcast channel | Menu requires appropriate delete authority; clear dialog forces the everyone path. Excluded, even when a renderer sends revoke=false. |

Source locations: `window/window_peer_menu.cpp:893–911`,
`boxes/delete_messages_box.cpp:115–181,348–368,530–571`,
`data/data_peer.cpp:1842–1857`, `data/data_histories.cpp:842–927`,
`apiwrap.cpp:2240–2344`. Desktop uses `max_id=0` in its non-Channel branch;
this profile deliberately uses the documented finite maximum **B** instead so the
review and local aftereffect have an exact upper boundary. It does not copy
Desktop's optimistic local clear, fallback joins/deletes, migration fanout or
retry behavior. This narrower choice is not a claim that Desktop uses B there.

Pinned `client/dialogs.py:405–479` shows why Telethon `delete_dialog` and
`Dialog.delete` are forbidden: they leave channels or remove self from groups
before deleting history. Use no `delete_messages` scan/loop, DeleteChatUser,
LeaveChannel, DeleteChat, DeleteChannel, DeleteParticipantHistory,
DeleteTopicHistory, DeleteSavedHistory, date filter or fallback.

Private source copies/hashes are in `CH-notes/chat-clear-history-batch-20261203`;
pinned artifact provenance comes from the existing Telegram source audit, not a
runtime import. Live documentation currently reports layer225; layer233 pinned
constructors remain wire authority. No MAX account/network research is needed.

## Frozen wire; reuse the existing pure observation

Preserve the existing broad method, open objects and optional-field meanings:

```text
chats.clear_history({account_id,chat_id,revoke?:bool|null,topic_id?:Id|null}) -> {}
core_to_plugin; chat.clear; timeout_seconds=60; progress=false
chat.clear capability parameters: {revoke:false}
```

Propose additive API **1.11.0**, with typed optional reviewed-profile fields on
the existing method/capability/result, not another native method. No schema,
protocol, version or count is changed at this documentation checkpoint. Existing
1.10/global callers retain their broad frozen meanings; they cannot use this
reviewed native subset. Do not globally tighten Empty or existing open objects.
The new profile requires genuine negotiated API minor>=11 and exact capability
`chat.clear:{revoke:false,review_profile:1}`; review_profile is strict integer1.

This profile accepts exactly five raw final params, all REQUIRED:
`{account_id,chat_id,revoke:false,topic_id:null,review:{proof_id,read_id,boundary_id}}`.
The nested review is closed and all three members are required. IDs are canonical
strings; reject duplicate/extra members, bool-as-ID, local IDs, coercion,
non-null topic, missing/null/true revoke and target/account overrides before any
remote work. proof_id is an opaque64-character lowercase hex native nonce,
read_id is the original positive signed64 JSON-RPC integer ID, and boundary_id
is the retained positive signed32 decimal B. App/Host supply this tuple from the
exact original read; the renderer never supplies it. No caller may choose B or
use an equal replacement proof, other user, deletion mode, repair or force flag.
Global capability only advertises method support, never permission or proof.
Both original negotiated method identities, `chat.get` and the reviewed
chat.clear object must be present. Do not treat truthy/missing objects or
`delete.for_me` as this capability. MAX advertises neither chat.get nor chat.clear.

A new preview RPC is unnecessary: `chats.get` already calls targeted
GetPeerDialogs and receives Dialog.top_message plus exact peer entities. Extend
that successful observation with a closed optional metadata object in the
already open Conversation.ext:

```text
ext.telegram.clear_history = {
  version:1, can_clear:boolean, kind:"dm"|"basicGroup"|null,
  boundary_id:Id|null, peer_label:string|null,
  proof_id:string|null, read_id:int64|null
}
```

All seven fields are required when this object is present. Eligible is literal
true plus concrete kind, canonical positive signed32 decimal B and safe nonblank
fresh peer label, the unique native proof_id and exact original raw read_id.
Unavailable, empty or unsupported means false and all five
nullable values null. Missing metadata means unsupported; it never becomes a
false-but-actionable review. Preserve other ext namespaces and older features.
Metadata/B/nonce values alone are descriptive, not self-authenticating authority.
Only the original successful tracked native read issues a private proof and its
opaque identity; Host accepts that identity solely from that exact read response
and stores it privately with B and the original read/owner metadata. Context
creation requires payload read_id equal the original published Host wire ID;
its raw response and outstanding read must have the same owner/run/connection.
It also requires matching original account/chat and a coherent fresh B, kind and
label. Payload IDs or a generic decoded Conversation cannot select another read.
App context is a different opaque key; never project native proof_id/read_id to
the renderer, cache, logs or persisted Conversation.ext. Other valid chats.get callers retain
ordinary behavior; only duplicate-free original raw
`{account_id,chat_id,topic_id:null}` can produce clear authority. A read with
omitted topic, extras, ambiguous envelope or failed validation cannot do so.
No content/avatar/member/history scan is necessary to review this operation.

Profile success is EXACT `{clear_history:{version:1,proof_id,read_id,boundary_id}}`,
all members required, strict version integer1, same scalar rules as the read,
and matching the consumed original tuple. This fits the
broad Empty object's forward-compatible unknown fields but needs a separate
typed profile decoder before generic Empty discards them. Bare `{}` is never a
reviewed-profile ACK. Host seals only a genuine correlated original final result
with this exact tuple and retained original read lineage; it cannot derive B or
proof identity from Empty, account/chat equality or the final request ID alone.

Add only typed App operations (both socket and Tauri), not renderer RPC access:
`reviewClearHistory({thread})` returns exactly `{thread,accountLabel,peerLabel,
kind,boundaryId,context,canClear}`; actionable fields are all concrete, context is
opaque and one-use, and canClear=true. Unavailable has the original thread,
safe accountLabel, null peerLabel/kind/boundaryId/context and canClear=false.
`clearHistory({thread,context})` returns a retained safe attempt receipt
`{thread,attempt,status}` with status `pending|acknowledged|unknown`.
`clearHistoryStatus({attempt})` only reads that original receipt; it performs no
RPC, refresh, confirmation or retry. All result keys are required, extras rejected
at these App seams. Invalid/stale/prepublication refusals can return existing
typed failures; once dispatch is possible, lost certainty must retain an attempt
and yield unknown. No boolean `confirmed`, raw B, plugin or replacement account
from the renderer grants final authority. App inventory changes are proposed
only; assign counts after implementation and verification.

## Original target and explicit human review

Capture original enabled AccountRow identity/birth/plugin, storage observation
and binding, actual authenticated host self ID, client/run/connection/handshake,
API/capabilities/registered method identity, existing non-gone ConversationRow
identity/birth/kind and whole-chat Thread with topic=null. A selected renderer
Thread, cached label, DTO or equal replacement row cannot supply authority.
Native independently retains its original actual client/sender/request/guard,
fresh full self User ID/access hash and exact input peer; host sees no hashes.
Use existing fresh-self/raw transport primitives from ADR0069/0070, with new
clear-specific proof and outcome types; creation/joining authority is not reusable.
The current raw_transport owner selector understands only create/join holders;
generalize its dispatch mechanically for a distinct clear holder. Never place a
clear operation into a create_owner/join_owner to make existing checks pass.

Under the existing native account sync lock, validate fresh self (human,
nonmin/nondeleted, is_self=true, exact host self identity), then exactly one
GetPeerDialogs for the original peer. Require one matching ordinary Dialog and
one matching full User or Chat, coherent actual marked ID/input peer and a
positive signed32 top_message B. Verify exactly one matching returned top
Message or MessageService with that ID and exact peer; unknown/missing/duplicate/
foreign/partial constructors do not establish B. Empty has no destructive proof.
Bound each native self/dialog read to1MiB, auxiliary users/chats/messages to256
each, safe labels to32KiB each and App review/receipt to128KiB. Validate the
complete envelope before choosing its unique target; no truncation or fanout.
User must be another nonmin/nondeleted/nonbot/nonsupport ordinary human;
exclude bot-forum/business/special peer modes. Chat must be exact active joined
nondeactivated/nonmigrated basic Chat, not ChatEmpty/Forbidden/Channel or a
redirect. Basic-group creator/admin/member roles do not widen self-only effect.
Unsafe labels, unknown used flags or contradictory identity refuse authority.

Retain detached scalar evidence, not mutable TL references. Native proof binds
self, target/input hash, kind, B, safe label, original raw read RequestContext/ID,
proof_id, account clear-generation and all original owner identities. Generate
proof_id once for that read, never reissue it within the run (per-run nonce plus
nonwrapping sequence; refuse rollover/collision). Final lookup is by that exact
proof_id, never by account/chat, latest proof, equal B or matching descriptive
fields. Compare the entire retained tuple and original owner/read/generation,
then atomically consume that exact entry into the one original attempt. Missing,
expired, replaced or mismatched entry sends zero deletes; no recapture/fallback.
App separately retains an opaque one-use destructive context, immutable safe
account label, fresh peer label, stable platform/chat identity and B from that
exact successful read. It must not reuse a flag/mute/TTL context for clearing.
Reuse the same combined64 settings/group proof+receipt budget as a twelfth
family; no extra pool, live-proof eviction or eviction of pending/unknown receipts.
Reserve the complete safe attempt receipt before final admission. Human waiting
holds metadata only, never job slots, account/thread locks or filesystem leases.

At EVERY external same-account chats.get admission, before SDK decoding,
validation, capability/auth replies, account-lock waits or any await, advance
that account's clear-generation and revoke its issued/provisional clear proofs
and future-publication authority of consumed clear attempts. Cover direct/raw,
ordinary App and sibling getters, including failed/malformed/unsupported reads.
Inspect all original account_id candidates before map collapse; an ambiguous or
unresolved scope conservatively revokes all clear authorities in this plugin.
Instrument every native ingress; no alternate handler/internal public call may
bypass this admission rule. An uninstrumented ingress makes the reviewed
capability unavailable. Existing authority-producing siblings apply the same
generation rule before their work. Actual tasks/receipts are never overwritten
or dropped by this revocation.

A read reserves its own new generation/provisional identity after that atomic
revocation. Publish a private proof and eligible response only if this SAME read
is still current, live and unexpired after all observations; later admission
prevents an earlier delayed read/result from issuing authority. Any getter
between review and final therefore kills the old proof, whether it yields B2,
the same B or an error. Reobservations inside the already owned final are raw
reads under that attempt, not external chats.get admissions; they issue no new
proof and cannot replace or renew its original tuple. An external getter after
publication may stop future rounds, but cannot rewrite the original attempt/B
or turn its genuine ACK into a different proof.

Each layer independently fixes its original monotonic admission before any
await: App A0 on review entry, Host H0 before publishing that original read,
Native N0 at raw read admission before validation/lock waits. App expires at
A0+60s; Host retains D_H=min(original App deadline,H0+60s), never a response or
final-admission deadline. Native independently retains D_N=N0+60s, including for
direct native callers without App. A held read/result at or after its layer's
deadline yields no authority; final admission, human waiting, lookup, response
serialization, refresh/read retry or positive offset never renews these clocks.
Native final and each raw round use min(D_N,original final-admission+60s), where
the second bound can only shorten D_N. App/Host final use their original earlier
deadlines and cancellation, not a fresh lease. Different process monotonic clock
values are not compared on the wire: every owner enforces its original bound;
Host expiry also revokes adoption and signals native cancellation. Native checks
its own deadline AND original RequestContext cancellation immediately before
each publication, without an intervening await, so receiving cancellation never
grants time until D_N. No guarantee of instantaneous cross-process cancellation
or withdrawal of an already published RPC is implied.

Native schedules autonomous expiry when N0 is recorded, not after successful
reads, and runs an equivalent cleanup on account/run/self/support loss. At expiry
remove unusable proof/provisional metadata and cancel its timer; invalidate the
same original attempt's future-publication permission. Admission/publication
checks remain authoritative even if timer callbacks are delayed. App/Host use
their corresponding original timers. Cleanup never depends on another request,
human interaction or status polling and never deletes pending/unknown receipts,
aborts actual work or releases its charges. Expiry before first publication
sends zero deletes; after any publication it forbids the next continuation and
leaves possible/partial effects unknown. Original sender/read/DB/drain ownership
continues until genuine settlement; metadata expiry is not work completion.

Final must be admitted and its first write published while every applicable
original authority check above passes. Opening settings, reload,
reconnect or matching cached values is not consent. The review names the safe
account, Telegram, peer and private-chat/basic-group kind, with whole-chat scope:

> Clear this account's history in this whole chat through the reviewed point.
> Messages that arrive later are kept. Other participants keep their copies.
> Contact Hub cannot undo this. Cached message records through this point will
> be removed after Telegram acknowledges completion; downloaded files, saved
> exports, backups and retained send records may remain.

Use a separate unchecked acknowledgement and a destructive **Clear history for
this account** button, alongside Cancel; no default focused destructive button,
keyboard shortcut submission, auto-submit, delete-for-everyone toggle or bulk
selection. Cancel before dispatch consumes/revokes the review without writing.
No real action is authorized by this ADR itself.

At final consume BOTH independent original proofs before sibling invalidation;
preserve the consumed native tuple/generation in the same attempt, never select
the new current account proof after that point.
Re-read fresh self and the exact dialog, target classification and latest ID.
Require the same B and same original target facts; a new top message, migration,
account/self/run/support change or expired proof requires another human review.
There is a race after this read: the fixed bound B makes later messages outside
the operation. No server CAS or remote transaction is claimed.
Existing authority-producing settings/group/contacts reads/writes, explicit
refresh, target/account changes and any new clear review/final invalidate all
sibling proofs, including this family, even when replacement reads fail. Extend
existing raw collision checks and UI capability/work fingerprints consistently.
Safe uncertain receipts survive refresh/remount/filtering and cannot authorize
another attempt.

## Dispatch, completion and actual work

Publish only raw messages.DeleteHistory(peer=original,max_id=B,just_clear=True,
revoke=False,min_date=None,max_date=None). Pin the real layer233 request/receive
constructors and original raw MTProtoSender boundary. Preserve the existing
client settings request_retries=0,connection_retries=0,auto_reconnect=False,
flood_sleep_threshold=0; verify them before publishing. No generic Telethon call
wrapper may replay the mutation or ingest guessed own updates.

Accept only genuine received exact messages.AffectedHistory: strict nonnegative
signed32 pts/pts_count/offset, correlated to the original request/sender.
Offset=0 completes the requested clear. A positive offset permits the next
identical B/peer/flags request only after that actual acknowledgement, with a
strictly decreasing positive offset and at most **128 total raw clear requests**.
This is acknowledged continuation, not retry after an uncertain request.
Check the SAME original Native deadline/cancellation and attempt generation
immediately before every continuation; no timer is restarted after an ACK.
No continuation after cancellation/revocation/deadline veto, malformed result,
nondecreasing offset or budget exhaustion; if any write was published, all such
cases are unknown/possibly partial, retry_safe=false. Never substitute offset
for B or restart with zero/unbounded maximum.

A genuine coherent prepublication validation failure is unavailable/no action
sent. A genuine server refusal can settle that actual RPC, but cannot undo an
earlier positive-offset round: after any accepted round, later refusal is
possibly partial/unknown. Lost/malformed replies, timeout, cancellation, process
loss or failed canonical cleanup after a possible dispatch likewise give a safe
unknown receipt. Reopening or a single empty history page cannot upgrade it to
success or authorize retry. Do not add a generic refusal taxonomy/error API extension.
A zero-offset acknowledgement plus the guarded local commit below is finite App
success; do not require a perpetual empty-chat observation.

Native/Host raw boundaries extend ADR0070's collision and late/drain ownership
rules for this method and authority-producing chats.get. Scan all original raw
ID candidates before filtering/decoding/replying, including duplicate/alias IDs
and collisions with older families. A malformed correlated live or late response
revokes adoption, not actual work: retain the SAME pending/task/request/receive
holder, account lane and drain ownership until original response settlement or
observed owned process exit with all actual workers settled. Bare EOF, waiter
loss and equal replacement records cannot release work. Strict correlated result
is the exact typed tuple ACK above; generic error framing follows the existing
strict checks. Extend collision scans to retained original read IDs as well as
outstanding reads/finals: ID reuse revokes future authority, never substitutes a
new original read. A late reply cannot heal revoked UI authority, mint another
proof or repeat cleanup.

Reuse the actual4 App settings jobs, nonwaiting account lane, native4/plugin pool
and account sync_lock. Acquire account lane then real whole-thread coordination;
do not copy chat_flags' older thread-before-account ordering into this new path.
Keep actual sender/read/callback/DB ownership through close/shutdown drains and
lost callers. UI pending and settled unknown are distinct: unknown may still have
actual work draining; hold its existing charges until that work truly settles.

## Canonical cache and History: necessary local extension

Current code has **no whole-clear effect**. `ordinary_actions.rs` and
`ingest/owned_actions.rs` operate on1–100 selected messages; generic deletion may
keep tombstones. `messages.delete` success/Empty cannot authorize clearing an
unselected chat. `History` has separate per-thread serial/inflight maps and owned
DB leases; App's action lock alone does not fence History, live ingest or cached
search/media projections. Database `media_file.message_id` uses ON DELETE SET
NULL; deleting message rows does not delete downloaded bytes.

Propose database-schema **16** only for a durable original-conversation clear
watermark and local generation. No migration/schema edit is made here. Proposed
API1.11 adds the typed profile above without another native method; do not promote
the verified inventory127. Use a sealed Host acknowledgement carrying original
storage/run/method/request identity, original read/proof tuple, exact conversation
incarnation and B into a new canonical clear-specific effect, analogous to
existing sealed group effects.
Neither arbitrary Empty nor metadata/renderer B may construct that effect.
Only the same original owned attempt can apply it once.

Before first dispatch, canonical admission must reject unresolved outgoing
send/outbox/sticker/file work for this original chat (including unknown sends),
noncanonical ordinary cached platform IDs and unsupported topic-bearing records.
Repeat the check under the actual writer guard; do not cancel/drop queued sends,
delete local echoes, reinterpret sent receipts or let clear race an admitted send.
Add a same-original-chat admission fence shared with every ordinary send producer
and managed/sticker/outbox dispatch, held by the actual clear job. Existing
settings account lanes alone do not serialize those send paths. No new send may
cross that fence until clear settles; earlier real send work must settle before
clear becomes actionable, rather than being aborted or declared finished.
Normal new messages may arrive; their IDs above B survive. This action never
cancels scheduled messages, edits drafts, clears folders/contacts/preferences,
leaves the group or deletes the conversation. Scheduled rows and independent
retained send/delivery/source receipts remain; disclose this limit.

At acknowledged zero offset, one original-owner canonical transaction must:

1. Recheck storage/account/self/run/capabilities and exact conversation birth/kind;
   establish a monotone watermark max(previous,B) for this same incarnation and
   advance its local History generation. A replacement conversation inherits no
   old clear authority or watermark.
2. Hard-delete ordinary canonical platform-message rows in this chat with numeric
   IDs<=B, including tombstones, across its whole supported scope. Include edit
   versions, reactions, FTS and existing managed-reference deletion accounting via
   canonical writer paths; do not bypass their revision/reference gates. Preserve
   messages>B, scheduled/local/outbox records and unrelated chats/accounts.
3. Invalidate previous history_state/history_gap cursors/edges and cached-page,
   search, pins/media/preview projections for this chat. Derive latest preview from
   surviving ordinary rows, not a fabricated remote empty message/unread state.
   Rebuild history state conservatively; do not stamp reached_start from Empty.
4. Commit watermark, generation and row/projection effects atomically locally,
   then publish one invalidation. Failure rolls back local changes and returns
   unknown; Telegram's already accepted effect cannot be rolled back.

After a genuine zero-offset ACK but failed local transaction, preserve the safe
receipt as unknown/cache stale. No automatic repair or remote replay follows;
this batch adds no separate local-repair command. Loss of original ACK authority
(including process restart before persistence) cannot be repaired with an empty
remote read or an equal recreated account/chat. This exceptional state does not
block finite success of an original ACK plus successful local transaction.

Every canonical ordinary ingress path (live/upsert/edit, recent/around/gap pages,
late response, managed sent-history reconciliation) must consult this durable
same-incarnation watermark and suppress IDs<=it. Every History result/state/gap
writer must capture generation at admission and recheck in its actual DB closure;
old generations may not repopulate rows, edges, cursors or UI projections after
clear. Existing actual blocking leases/serialization remain held until settlement;
revoking adoption never aborts a DB closure. A serialized writer transaction is
sufficient for local linearization; it is not remote atomicity. Old projections
must be discarded on generation change, including cached navigation and open
media references. New reads may resume above the watermark after completion.

On unknown, do not manufacture a watermark, purge cached content or display an
empty chat. Invalidate displayed certainty and explain that clearing may have
partially completed; keep cached records marked as potentially stale. No generic
refresh proves completion of a lost write. A subsequent separately reviewed
attempt can clear its freshly observed boundary after actual work settles; never
automatically replay the old one. This may re-clear an overlapping range and must
be explicit. Safe receipts retain only status/scope/labels/owner identity, not
message content, hashes, raw errors or secret protocol material.

Local hard deletion is **not secure erasure**: SQLite WAL/free pages, backups,
exports, retained sending records and downloaded/managed media can retain data.
This operation neither unlinks managed files nor runs GC and does not promise
filesystem deletion; existing retention/reference rules govern later cleanup.
Privacy copy must say this before consent, and must not claim remote/device-wide
purging. Platform threads remain separate; preserve left-aligned incoming and
outgoing bubbles and accent-only recoloring.

## Review and acceptance boundary

Root review must accept the finite B-bound self-only subset, metadata/proof
coherence, schema16 watermark/generation and ingress coverage before assigning
builders. No counts/readiness promotion follows from this proposal. Changes to
this boundary need contract review, not silent expansion during implementation.

The later bounded synthetic acceptance batch must cover pinned request bytes and
real raw receive holder, self/peer/B mismatch, empty and unsupported peers,
revoke/topic/default/duplicate rejection, named human review and one-use expiry,
sibling collisions/raw late frames, offset0/positive/decreasing/budget/partial
refusal, no retry/leave/delete/scan, and correct held work on cancel/timeout/exit.
CLR-001 regressions: hold original App B/proof; admit valid/failed direct raw and
ordinary sibling getters producing B2 or an equal-B replacement; old final sends
zero deletes. Delayed older reads cannot issue proof after newer admission;
missing/wrong/reused tuple and bare Empty cannot seal an ACK. Exact original
proof control publishes only B and seals only its matching typed receipt.
CLR-002 regressions: held read/result and direct-native/no-App entry expire at
N0+60s; final admission, positive offset and equal replacement never renew that
original authority. Delayed timer still fails publication-time checks. Expiry
before first publication sends zero deletes; expiry/cancellation between genuine
positive-offset rounds sends no next request and retains actual drain ownership
and unknown/possibly partial status. Idle/run/account/support cleanup needs no
next request and does not evict pending/unknown receipts.
Canonical fixtures must exercise restart persistence, stale History/live/edit/
search/media/page/sent-reconciliation inputs, rows>B and scheduled preservation,
replacement account/conversation, pending sends, FTS/version/reference cleanup,
post-ACK DB failure and rollback without claiming remote rollback. Both transports
must agree on fixed params and pending/acknowledged/unknown presentation. Inspect
changed desktop/mobile/keyboard review once and then run the required cloud gates;
no local runtime/test/build/import/dependency work or real chat operation belongs
to this documentation checkpoint.
