# ADR0074: original-account explicit group and channel leave

Accepted 2026-12-05 after focused root contract review. Typed-seam review,
implementation and independent runtime/consumer verification remain required. Baseline `38281f5` contains verified ADR0073
merge `0b90923cbbb380e517e91270277347fb2bf71711`: App132/nativeTelegram103 of127,
API1.12/database-schema16, Verify47531011668. This document changes no code,
version, inventory or readiness. Continuous application work was resumed; this
proposal authorizes no real-account action, runtime, dependency work or publication.

## Bounded result and evidence

Offer **Leave group** / **Leave channel** for one existing whole ordinary basic
group, supergroup or broadcast channel, as the original authenticated human
account. Require a separate fresh immutable human review and one named final
button. Creator-owned groups/channels are unavailable in this slice. Exclude
private users, Saved Messages, bots/service accounts, secret chats, topics,
forum parents, migrated/deactivated/forbidden/min peers, gigagroups, monoforums,
community-linked special peers and paid/subscription memberships. A public
username does not by itself exclude an otherwise ordinary joined peer; it is
never used to resolve or redirect the target. MAX remains unsupported.

Leaving may remove server access to history and future messages; returning may
need an invitation or approval. Contact Hub provides no undo or automatic rejoin.
Do not delete history, delete a group/channel, remove another member, follow a
migration/linked-peer redirect, modify notification/folder settings or sign out.
The existing local conversation/history and downloaded files are not purged by
this operation. This is a finite useful subset of frozen `chats.leave`.

Pinned Telethon1.46.0/layer233 TL and generated request/receive source establish:

```text
messages.deleteChatUser#a2185cab flags:# revoke_history:flags.0?true
  chat_id:long user_id:InputUser -> Updates
channels.leaveChannel#f836aa95 channel:InputChannel -> Updates
messages.getFullChat#aeb00b34 chat_id:long -> messages.ChatFull
channels.getFullChannel#8736a09 channel:InputChannel -> messages.ChatFull
channels.getParticipant#a0ab6cc6 channel:InputChannel participant:InputPeer
  -> channels.ChannelParticipant
```

The official [channel leave method](https://core.telegram.org/method/channels.leaveChannel)
is the channel/supergroup operation; its creator refusal confirms that leaving
is not deleting an owned channel. The [basic-group method](https://core.telegram.org/method/messages.deleteChatUser)
removes the specified user and has a distinct history-revocation flag. Bind that
user to `InputUserSelf()` and never set `revoke_history`. The
[self-participant read](https://core.telegram.org/method/channels.getParticipant)
and [basic full read](https://core.telegram.org/method/messages.getFullChat)
provide purpose-specific membership observations. A failed membership read is
not a successful leave and is never adopted as another operation's result.

Pinned `telethon/client/dialogs.py:405–479` uses LeaveChannel for a Channel;
for a basic Chat it calls DeleteChatUser(InputUserSelf), then DeleteHistory for a
human account. Therefore `delete_dialog`, `Dialog.delete`, generic client calls,
entity resolution and high-level convenience leave/delete wrappers are forbidden.
Use only the exact purpose-owned raw request described below. No DeleteHistory,
DeleteChat, DeleteChannel, EditBanned, kick, export/import invite or second mutation
may be a cleanup, fallback, continuation or retry.

Wire authority is the locked1.46.0/layer233 source, including generated
`telethon/tl/functions/{messages,channels}.py` and receive constructors. Its
[upstream tagged TL](https://codeberg.org/Lonami/Telethon/src/tag/v1.46.0/telethon_generator/data/api.tl)
and the wheel artifact/digest recorded in `plugins/telegram/uv.lock` identify the
pin. Current official pages report layer225; they support semantics, not an
unreviewed replacement of layer233 constructors. For example current Channel
constructor differs from the pinned one. Keep private source copies/hashes and
prior verified artifact provenance; do not import/install Telethon to inspect it.
No claim that these methods promise unchanged membership on other devices or a
server compare-and-swap follows from their signatures.

## Frozen seam and minimal additive profile

Keep the broad method, open objects and optional/null behavior unchanged:

```text
chats.leave({account_id,chat_id,delete?:boolean|null}) -> {}
core_to_plugin; chat.leave; timeout_seconds=60; progress=false
```

The broad DTO's omitted/null/delete values are not redefined globally. This
profile implements only explicit `delete:false`; missing/null/true and nonboolean
delete are refused before mutation. In particular false is not inferred from a
decoded `Option<bool>` default. `delete:true` is not silently mapped to
revoke_history or a leave-plus-history sequence. Designing deletion is separate.

Propose additive **API1.13.0**, no new native method and no database migration.
The current boolean-only chat.leave capability needs an additive parameter object:

```text
chat.leave:{review_profile:1,delete:false,kinds:["basicGroup","supergroup","broadcast"]}
```

All three members required, closed; strict integer1, literal false, exact ordered
unique kind list. Preserve old boolean capability decoding elsewhere. Require
genuine original initialize API major1/minor>=13, literal `chat.get:true`, and
actual registered original `chats.get`/`chats.leave` method/handler identities.
Older, missing, truthy or lookalike advertisements cannot enable this subset;
older unrelated features keep their negotiated behavior. Publish this object only
when raw ingress/result validation, raw sender pins, ownership and proof controls
are all active. Capability denotes support, never permission or human consent.

Reuse targeted `chats.get`; no extra preview RPC or secret getter parameters.
Only its original duplicate-free raw `{account_id,chat_id}` may issue a leave
proof. Add the following optional object in already open Conversation.ext:

```text
ext.telegram.chat_leave = {
  version:1,can_leave:boolean,kind:"basicGroup"|"supergroup"|"broadcast"|null,
  peer_label:string|null,proof_id:string|null,read_id:int64|null
}
```

When present, all six fields are REQUIRED and this object is closed. True means
all four nullable fields are concrete, the safe nonblank peer_label agrees with
the same observed conversation title, and the original read passed all target
and ownership checks. False means those four fields are all null. Missing means
unsupported. Failed/malformed/foreign reads fail; unsupported peer classification
or full proof capacity can return an ordinary safe conversation with false/null
metadata. Ordinary Conversation title/about/kind/ext omission behavior stays
unchanged. A renderer DTO, null-to-empty conversion or matching cached row cannot
mint proof. Strip native proof fields from App views, DB, logs and receipts.

proof_id is one unique opaque64-lowercase-hex native token, using a per-run nonce
and nonwrapping sequence; never reissue a consumed/expired token. read_id is the
exact positive signed64 integer JSON-RPC ID of that original published read.
Host validates it against its real wire ID before generic DTO projection. The
private native entry retains original read owner/generation, self, peer and
classification; lookup by account/chat or an equal replacement tuple is forbidden.

The reviewed final's raw params are EXACTLY:

```text
{account_id,chat_id,delete:false,review:{proof_id,read_id}}
```

All four outer and both review members required, no extras/duplicates/coercion.
Use canonical original account and marked peer IDs; reject user IDs, aliases,
local IDs, topic, target/user override, path/link/username, force or repair fields.
The Host supplies the tuple from its noncloneable retained review, not caller
values. Atomically consume that exact Native/App proof before sibling invalidation;
retain it in the same actual attempt. A newer equal observation cannot replace it.

Only a genuinely acknowledged original final returns the exact reviewed result:
`{chat_leave:{version:1,proof_id,read_id}}`. Both nested/outer objects are closed
for this profile, with all members required and the exact consumed tuple. Broad
Empty remains forward-compatible and serializes as before; new strict raw typed
profile validation must happen before generic Empty discards extension data.
Bare `{}`, forged metadata or a matching current peer is never a reviewed ACK.
Do not add a generic error taxonomy or global Empty requirement.

## Original observation, human lifetime and invalidation

Capture original enabled AccountRow identity/birth/plugin, storage observation,
authenticated human self, original client/run/connection/handshake and registered
methods/capabilities/manifest. Capture the existing non-gone ConversationRow
identity/birth/kind and whole-chat Thread with topic=null. Native independently
retains actual SDK Account/params/data, RequestContext/raw ID/connection, sync
lock, original sender and receive interval. An equal account/self/row after
stop/start, removal/re-add, reconnect or capability A–B–A is a different owner.

Under the existing native account sync lock, use purpose-owned raw fresh self
and exact GetPeerDialogs plus the targeted full membership observation. The
self read must be one complete human self User with original positive signed64
ID/nonzero access hash, is_self=true, nonmin/nondeleted/nonbot/nonsupport. Use
existing pinned fresh-self primitives, never cached get_me or a resolver.
Require one matching ordinary Dialog and unique full peer entity/input peer
with the original canonical marked ID. Validate whole response envelopes before
selecting the unique target; no truncation, duplicate IDs, foreign identity or
fallback from empty/forbidden/min constructors. A stale local dialog alone is
not membership.

Initial numeric peer binding is cache-only: construct InputPeerChat from the
original basic-group ID; for a Channel require the original account's typed
local session/cache InputPeerChannel with that exact ID and nonzero hash. A
memory-cache type/ID collision, missing hash or unavailable typed local entry
grants no leave authority. An asynchronous local session read remains owned and
drained like any other subtask. No username lookup, hash-zero network discovery,
dialog scan or high-level get_input_entity fallback may mint a leave proof.
Ordinary getter fallback behavior can remain available without this proof.
The subsequent raw reads must independently corroborate that cached input; cache
availability alone never authorizes mutation.

For **basicGroup**, exact active Chat, left=false, creator=false,
deactivated=false and no migrated_to; exact ChatFull ID; exact ChatParticipants
chat_id and complete bounded participants vector containing exactly one original
self ChatParticipant or ChatParticipantAdmin. Creator/forbidden participants are
unavailable. The mutation uses this original positive chat ID and InputUserSelf,
never a user supplied by UI or an arbitrary equal InputUser.

For **supergroup/broadcast**, exact full Channel, min=false, left=false,
creator=false, nonzero access hash; exactly one of megagroup/broadcast identifies
the kind. Reject forum/gigagroup/monoforum/linked-community/special paid modes and
any subscription-until value in entity or participant. GetFullChannel must agree
on the exact channel identity. Raw GetParticipant(original InputChannel,
InputPeerSelf()) must return exactly the original self in a supported joined
ChannelParticipantSelf/ChannelParticipant/ChannelParticipantAdmin constructor,
not Creator/Left/Banned, with coherent full self auxiliary identity. A linked
ordinary discussion relationship is never followed or mutated: only the exact
reviewed peer is a target. Unknown used flags, malformed rights or contradictory
kind/membership refuse authority; admin status never authorizes deleting a peer.

Snapshot only detached scalar facts needed to revalidate original identity,
kind/title/membership and input hash; do not hold mutable TL entities as truth.
Fresh safe literal account/peer labels<=32KiB each; native envelopes<=1MiB,
users/chats/updates/participants<=256 each; App/native reviewed result<=128KiB and
framed reviewed JSON<=132KiB. Validate complete envelopes and reject overbounds,
never truncate to make an actionable target. Participant/full reads are targeted,
not member pagination or history scans.

Native joins the existing combined64 settings/group proof+receipt budget as one
new family. App joins the existing combined64 chat_flags settings/group
proof/receipt/watch budget, not the separate user-context128 ledger. Charge
provisional reads as well as actionable reviews and final receipts; no live
proof/pending/unknown eviction and no separate extra pool. At capacity refuse
new admission. Tokens share existing cross-family uniqueness checks. Metadata
cleanup cannot release actual work. Human waiting retains detached metadata only:
no network task, DB binding, account root, worker slot, thread lock or FD.

Independently fix each layer's original monotonic admission BEFORE validation,
locks or awaits: App A0, Host H0, Native N0. Each expires at original admission+60s;
Host clamps to the earlier original App expiry, final admission cannot renew any
bound. No process's monotonic clock is sent for cross-process comparison. Check
original cancellation/deadline/owner immediately before publication without an
intervening await. Receiving a cancel never grants time until another timer.
Autonomous expiry removes unused metadata and revokes future publication, even
without polling/new requests. It does not erase pending/unknown receipts, cancel
actual original sender work, or release its charges. A successfully transferred
result owns its token: a stale watchdog deadline after terminal Work.input claim
must not revoke it; explicit origin/collision revocation remains independent.

EVERY external same-account chats.get/leave and existing authority-producing
settings/group/user/contact admission revokes this family's issued/provisional
proofs and future-publication authority before decoding, capability failures,
account-lock waits or any await, including failed/malformed/unsupported ingress.
Inspect all original account_id candidates before map collapse; unresolved or
ambiguous scope conservatively invalidates all affected plugin authorities.
Extend the existing Native raw boundary, direct/internal and Host/App synchronous
admission paths. No uninstrumented alternate ingress may advertise this profile.
A leave read reserves its own new generation after invalidation and publishes
only if that SAME read still owns it; a delayed older result cannot resurrect.
Sibling invalidation at final excludes only that atomically consumed original
attempt, never a recaptured latest proof. A later external operation still revokes
that attempt's future-publication permission. Internal preflight reads do not
become external getters, issue new proof or extend expiry.

At final, under the same actual holder/lock/deadline, repeat fresh self, exact
dialog/full and joined-self membership observations. Require original self/input
peer/hash, peer kind/title, supported classification and self role to remain the
same. New messages, participant counts and unrelated about text do not change
this leave intent; they cannot select another target either. Membership/creator/
role/title/run/support changes require a new explicit review before any mutation.
No server CAS is claimed: membership can change on another client after preflight.

## One native mutation and narrow acknowledgement

Use a new leave-purpose holder over existing raw_transport mechanics. Mechanically
extend owner dispatch; never place leave into a clear/create/join holder. Preserve
pinned MTProtoSender send/receive, request serialization, TLRequest.read_result,
known receive constructors, complete lossless byte consumption, exact request
identity/req_msg_id and original transport drain evidence. Original first-write
publication/correlation bookkeeping must be synchronized across each synchronous
poll/write decision; never mark bytes published before a real positive write,
never keep a mutex through Pending/await, and refuse unsolicited prewrite replies.

Send exactly ONE raw mutation:

| Reviewed peer | Only final request |
| --- | --- |
| basicGroup | messages.DeleteChatUser(original chat_id, InputUserSelf(), revoke_history=False), with revoke flag absent on the wire |
| supergroup or broadcast | channels.LeaveChannel(original InputChannel(id,access_hash)) |

No continuation, sleep/flood retry, generic client(request), exported sender,
automatic reconnect or update-assisted substitute. Preserve request_retries=0,
connection_retries=0, auto_reconnect=false and flood_sleep_threshold=0.

A reviewed ACK requires the genuine original RPC_result for that exact submitted
request, decoded through the pinned raw receive path as a complete bounded
Updates or UpdatesCombined envelope, with valid scalar/auxiliary identities and
no duplicate/contradictory used target facts. Reject trailing data, unknown TL
flags/constructors and foreign req_msg_id. Other Updates-family constructors,
including UpdatesTooLong/short forms, do not establish this bounded profile ACK;
the actual receive can still drain work while the user outcome remains unknown.

The method's successful original reply acknowledges the leave command to the
explicit input peer/self; no matching UpdateChannel, service message, broadcast,
chat list or later getParticipant result can replace that reply. The result need
not echo the peer, and an unrelated auxiliary peer is not adopted as the target.
No post-leave getter is necessary to mint ACK: it could race another client and
would not prove this mutation. The UI says **Telegram acknowledged this leave**,
not that the user can never rejoin, all other clients updated, private history was
erased, or current membership is permanently absent. An ordinary explicit refresh
can obtain a new observation, never heal/retry an older unknown receipt.

Do not infer a definite no-effect refusal from SDK error class or USER_NOT_PARTICIPANT,
CHANNEL_PRIVATE, USER_CREATOR, equality with a later membership state, or an
unmarked/forged exception. This slice adds no settled-refusal detail. Once native
final publication is possible, any missing/malformed/error/lost result is unknown,
nonretryable. A genuinely received error/drained original sender can release actual
work while leaving that safe unknown receipt. Local validation/stale proof refusal
before possible dispatch can use existing safe typed errors. No blanket success
on an already-left peer, error swallowing, rollback or automatic repair exists.

## Host, App and original work

Host exposes purpose-specific noncloneable LeaveReview/LeaveAck, captured from
that original published chats.get and exact original final correlation. Keep
raw tuple/handler/connection/origin/generation pins across every await. Generic
call_raw/typed chats.leave routes on a plugin advertising this reviewed profile
must refuse before wire;
a generic decoded Conversation or Empty cannot construct the sealed authority.
SDKs validate the exact capability/read/review/ACK profile before raw-to-Value or
Empty/DTO projection, while preserving old broad serialization on older peers.
Platforms without the same original storage/runtime ownership seams remain
unavailable; do not provide a permissive generic fallback to make them compile.

Reuse the actual Native four-job settings pool, nonwaiting original account
lane and sync_lock, and the existing App chat_flags four-job/shared account lane.
No parallel four-job pool or queued acquisition. Final also takes existing
whole-thread action coordinator, in established account-before-thread order, so
clear/leave/member/settings and ordinary thread actions cannot race past the
same original admission. Extend existing cross-family admission invalidation
rather than creating unrelated write locks. Related same-account user/contact
work must participate in current shared coordination; contention fails before
publication without selecting a fresh owner.

After admission retain exactly the same actual permit, account lane, original
AccountStorageBinding/root work and lifetime through writer queue/Pending/partial
write/flush, native sender, receive/result/drain and DB/projection completion.
The writer retains its original owner even if the response record has settled.
Cancellation/timeout/malformed data/EOF/caller loss can revoke future authority,
never declare actual completion. Invalid/malformed responses retain charges until
genuine original drain or actual process exit plus writer/reader join. Logical
stop/reset or a replacement account is no release proof. Account removal remains
vetoed by real outstanding work, including rearmed refusal/removal races.

App reserves the complete safe receipt before final admission and consumes the
exact review synchronously before awaits. Once possible dispatch exists, lost
caller/socket/dispatch reply or source invalidation yields retained unknown and
no replay. A safe receipt stores original Thread, safe labels, opaque attempt and
status only, not native proof/hash/self TL data, raw error, invitation or drafts.
Keep pending/unknown across remount/account A–B–A/read/locale/filter/transport loss.
Receipt eviction is not a way to free capacity. Human token discard cannot cancel,
remove or change a consumed receipt or its actual task.

Add exactly four closed typed App operations on BOTH socket and Tauri:

```text
reviewChatLeave({thread})
  -> {thread,accountLabel,peerLabel,kind,context,canLeave}
discardChatLeave({thread,context}) -> null
leaveChat({thread,context}) -> {thread,attempt,status}
chatLeaveStatus({attempt}) -> {thread,attempt,status}
```

Every shown member required. Thread is the original closed accountId/chatId/
topicId object with explicit topicId:null. Review has canLeave=true plus concrete
peerLabel/kind/opaque128-bit context from the original read; unavailable has false
and null peerLabel/kind/context, with original thread/safe account label. Final
and status use exactly pending|acknowledged|unknown. Status performs lookup only,
no RPC/readback/renewal/retry. Renderer supplies no delete flag, target kind/label,
native proof, user, boolean confirmation or replacement account.

Discard is pure exact-token synchronous metadata cleanup. Missing/already-discarded
tokens return null; malformed fields fail. It may discard only its original unused
review, with original thread match. Late old/revoked cleanup must not invalidate
a newer review or consumed attempt; never recapture by account/chat. Cancel,
disposal and late unadopted results use this seam without jobs, DB leases or RPC.

A leave admission synchronously invalidates affected thread/settings/member/
join/leave proof and source watches before await, even if it later fails. Add the
narrow App-only change `{kind:"chatInvalidated",accountId,chatId}` for affected
original scopes, reporting observation loss rather than membership success. It
adds no Core protocol event or native method. One actual admission emits at most
one notice per affected scope across all proof/watch branches; a second genuine
external admission still emits its own notice and fences a held original read.
Do not broadly ignore all notices while busy. Lag/reset discards old authority;
late settings results cannot re-enable leave.
Do not clear unrelated threads/composers/viewers/outbox, merge platform chats,
automatically refresh membership, or optimistically remove the conversation.

Acknowledgement does not write is_gone, delete Conversation/Message/FTS/media rows,
apply a clear-history watermark or remove local files. Keep cached history readable
with an explicitly labelled acknowledged/unknown leave receipt. Existing normal
manual sync may later update dialog visibility under its own established semantics;
it is not part of this ACK or a hidden destructive aftereffect. Other actions
still require their own fresh current observations/consent. No durable membership
or global no-future-send guarantee is claimed; no database-schema17 is proposed.

## UI and verification sequence

Place the action in existing whole-chat settings, only with exact negotiated
support and a completed active change subscription before read admission. No
topic-menu promotion, cached permission boolean, mount/focus/Enter/locale-triggered
read or mutation. One explicit Review performs the owned original read; the review
is immutable and identifies account, Telegram, peer and exact group/channel kind.

English review warning:

> Leave this group/channel as this account. You may lose access to its Telegram
> history and new messages. Returning may require an invitation or approval.
> Contact Hub will keep its existing cached history and files. This does not
> delete the group/channel or other participants' messages. There is no automatic
> rejoin or undo here.

Equivalent Russian labels **Покинуть группу** / **Покинуть канал** and localized
warning/receipt statuses are required. Use one unchecked acknowledgement,
**Leave this group** / **Leave this channel** final and Cancel. Cancel is initial
focus; no default destructive focus, Enter shortcut, auto-submit, delete-history
checkbox, bulk target or rejoin button. Escape dismisses review with safe focus
return. Account/thread/support/run changes discard the review without transferring
it; pending disables related final controls until original outcome; unknown
remains nonretryable and separately discoverable after remount. Acknowledged
permits no automatic follow-up join/read/delete; a fresh explicit review is a
new human action requiring a new actual original joined-state read.

After root contract acceptance, implement and review the typed seam FIRST; only
then Native/Host builders, one focused independent runtime-boundary review, then
App/UI builders and one focused consumer review. Close concrete findings without
repeating full audits. Required isolated changed-source Actions cases include:

- Frozen absent/null/false/true delete and Empty behavior; strict new six-field
  metadata/four-field params/nested review/ACK shapes, raw duplicate/extra/null,
  bool-as-ID/version, handler/API/capability identity and both SDK raw dispatch.
- Original human self and each supported peer kind/role; creator/left/min/forbidden/
  migration/topic/forum/giga/mono/community/paid/foreign/duplicate/trailing envelope
  refusals; known title/hash/kind/self membership preflight change and safe labels.
- Exactly one corresponding raw leave; zero history/delete/kick/resolve/rejoin/
  retry calls; genuine own reply versus matching update/later read/foreign final ID,
  unsupported reply constructor and unmarked SDK errors; error drain versus unknown.
- Proof/read-ID uniqueness/collision/expiry and no renewal; all external raw/direct
  invalidation paths before awaits; provisional read loss and delayed publication;
  stale watchdog after terminal claim cannot cancel a settled result.
- Actual first-write publication race, prewrite/Pending/partial/held flush, caller
  loss/malformed/timeout/EOF/stop/drain and original storage/account removal veto;
  writer owner remains after result settlement until actual flush/drop.
- Shared Native/App four jobs, combined64 proofs/receipts/watch saturation without
  live/unknown eviction; account-before-thread contention with existing operations,
  reserve-before-dispatch and exact-token late discard versus newer review.
- Socket/Tauri exact four-operation behavior and lost final response; immutable
  review, no optimistic delete/purge or background refresh, stable unknown receipt,
  unrelated thread/viewer/composer preservation and no account A–B–A adoption.
- First changed EN/RU desktop/375 review/pending/unknown surfaces and long literal
  labels, complete warning/control visibility, safe focus/Escape inspected once.
  Full coherent current-source CI retains actual Native SDK-to-Host and genuine
  ProfilePhoto WebKit markers and both executables before promotion.

Candidate arithmetic only: native104/127 (23 pending), App136, API1.13/schema16,
with zero added native method. Keep verified App132/native103/127/API1.12/schema16
until implementation, focused reviews, coherent cloud evidence and changed UI
inspection complete. No real account or whole-application acceptance follows.
