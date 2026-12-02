# ADR0070: original-account explicit join by private invite

Accepted for bounded source implementation after root contract and clarification
review, 2026-12-02. Runtime, cloud and real-account acceptance remain pending.
Base `15e534b97c7fda709e44e31e0d4014a1701ea412` is verified main after
ADR0069 (App120/nativeTelegram98 of126, API1.9/database-schema15,
Verify46946082134). The owner resumed continuous application work. This document
changes no code, registry, capability, schema, UI or verified count and authorizes
no real-account operation. Root reviews this concrete contract before foundation
or consumers start. ADR0069 creation and ADR0060 link-management authority cannot
authorize joining; neither can a photo permit, contact choice or selected Thread.

Join once as the **original authenticated account**, using one explicitly entered
private invite and a separate immutable human review. Initial actionable subset:
an original `ChatInvitePeek` with an exact full private ordinary **supergroup**
identity and successful targeted Full observation. Exclude basic groups,
broadcasts, forum parents/topics, public usernames, linked/discussion/geographic/
giga/mono/community groups, paid/subscription flows, browser/bot/WebView gates,
intentional approval-request flows, migration and chat-list/folder invites.
An ordinary ID-less `ChatInvite` is readable but not actionable in this slice.
This conservative current-client subset is smaller than the frozen method.

## Frozen seam and actual pinned result

Keep the existing schema, registry entry and SDK semantics unchanged globally:

```text
group.join_by_link({account_id,link}) -> {chat_id?:Id|null,pending:boolean}
core_to_plugin; capability group.join_by_link; effective timeout_seconds=60
progress absent (no progress route)
```

`schemas/methods/groups.json` requires account_id/link and only pending in the
result; both objects are open. Rust `GroupJoinByLinkResult.chat_id:Option<Id>`
currently collapses absent/null and omits None on serialization. Preserve that
behavior for the frozen broad DTO. pending=true means **a request was filed**,
never approved/joined; pending=false alone does not distinguish an already-member
observation from a new join and does not prove a concrete target.

Pinned Telethon1.46.0/layer233 SOURCE, including generated receive constructors,
actually declares:

```text
messages.checkChatInvite#3eadb1bb hash:string -> ChatInvite
chatInviteAlready#5a686d7c chat:Chat
chatInvite#5c9d3702 ... title/about/photo/count/participants/flags ... (NO chat ID)
chatInvitePeek#61695cb0 chat:Chat expires:int
messages.importChatInvite#de91436e hash:string -> messages.ChatInviteJoinResult
messages.chatInviteJoinResultOk#445663a7 updates:Updates
messages.chatInviteJoinResultWebView#61ca29d3 bot_id:long query_id:long users:Vector<User>
```

The generated ImportChatInviteRequest serializer writes `0xde91436e`; Ok wraps
Updates. **Bare Updates is not the pinned import result.** The current official
[method page](https://core.telegram.org/method/messages.importChatInvite) still
shows layer225's older `#6c50051c -> Updates`; use it for documented semantics and
raw refusal names, not as the layer233 wire signature. Private pinned source
copies/provenance record this discrepancy; no runtime import is needed.

The official [check method](https://core.telegram.org/method/messages.checkChatInvite)
is a validity/info read. Its [Peek constructor](https://core.telegram.org/constructor/chatInvitePeek)
and [invite documentation](https://core.telegram.org/api/invites#invite-links)
provide concrete chat identity and expiring anonymous access for supergroups and
channels. Peek is **not membership** and does not expose a link's request_needed
flag. A channel's join_request=false alone cannot prove this invite bypasses
approval. The [ordinary preview](https://core.telegram.org/constructor/chatInvite)
has no ID; title/photo/member equality cannot fill that gap. The
[Already constructor](https://core.telegram.org/constructor/chatInviteAlready)
describes already joined, rather than acknowledgement of a new import.

The [join-request documentation](https://core.telegram.org/api/invites#join-requests)
identifies INVITE_REQUEST_SENT as a filed request. This profile does not intentionally
submit one or claim approval. An unexpected such original response is conservatively
an unknown, nonretryable join outcome with **no Open**, not a no-effect refusal.
No supported Native/App success emits pending=true. Preserve that possibility in
the frozen broad DTO; strict profile consumers reject it as unknown rather than
globally narrowing the schema or relabelling it joined. A separate request flow
and accepted-membership tracking are outside this batch.

## Literal input and one necessary pure preview

Native final input is EXACT raw `{account_id,link}`, both required strings, no
extra/duplicate members. account_id is the original canonical account identifier.
Do not accept chat_id/topic/context/hash/pending/join_as/user_id/force/repair or
an account override. Validate raw presence/types/duplicates before SDK decoding.
App emits precisely those two keys from retained original review, never UI edits.
This is a narrower native profile, not a change to globally open frozen objects.

Reuse ADR0060's conservative literal syntax: ASCII `https://t.me/+HASH` or
`https://t.me/joinchat/HASH`, HASH one or more `[A-Za-z0-9_-]`, total<=2048 UTF-8
bytes. Exact scheme/host/raw path; no whitespace/control/NUL, percent escapes,
Unicode, userinfo, explicit port, query/fragment, backslash, trailing slash or
normalization. Do not trim, decode/rebuild, accept public usernames or tg schemes,
follow redirects, fetch/unfurl, or validate by importing. Extract the exact hash
only for the raw Telegram read/import. Alternate syntax remains unsupported, not
an assertion that Telegram forbids it.

The frozen mutation cannot safely supply a human preview or distinguish Already
before importing. chats.get requires a known chat ID and existing settings App
readers require a real row; neither can identify an arbitrary invitation. Add only
this pure seam after root acceptance:

```text
group.preview_join_by_link.params EXACT {account_id,link}
group.preview_join_by_link.result EXACT {
  chat_id:Id|null,title:string|null,about:string|null,kind:"supergroup"|null,
  state:"eligible"|"already_member"|"unavailable",can_join:boolean
}
core_to_plugin; capability group.join_by_link.preview
timeout_seconds=60; progress=false
```

All six fields are REQUIRED, including explicit nulls in both transports/SDKs.
The following is the complete coherence matrix; App adds required accountId and
context to these six projected fields, giving exactly eight required fields:

| Native state → App state | can_join → canJoin | chat_id → chatId | title | about | kind | App context |
| --- | --- | --- | --- | --- | --- | --- |
| eligible → eligible | true | concrete canonical marked PeerChannel ID | safe nonblank observed title | complete safe Full about, empty allowed | supergroup | original opaque review context |
| already_member → alreadyMember | false | concrete canonical marked PeerChannel ID | safe nonblank observed title | complete safe Full about, empty allowed | supergroup | null |
| unavailable → unavailable | false | null | safe observed string or null | safe observed string or null | null | null |

Native eligible requires the supported exact Peek+Full+self observations and a
retained original native proof. already_member requires fresh exact supported
Already+Full+self-participant evidence and retains no join proof. Unsupported
Peek/Already and valid ordinary ID-less ChatInvite use ONLY unavailable: do not
export their otherwise known ID/kind or claim supported membership. Each nonnull
unavailable title/about must be a safe literal string from that original read;
each unknown field is explicit null. Empty about means observed empty, never
missing. No cached/fabricated labels or null-to-empty conversion. Request/paid/
broadcast/public/scam/fake/gated forms remain unavailable; malformed, failed,
foreign or incomplete required reads fail rather than manufacturing a preview.

Both native and App decoders reject every other combination, including false
eligible, true already_member/alreadyMember, partial concrete facts in either
supported state, unavailable ID/kind/context, missing fields and unknown states.
The table gives the exact state mapping; no case folding or generic snake/camel
conversion. No link echo, native context, hash, self identity, access hash, photo,
participants or expiry timestamp crosses the native result. A boolean/DTO cannot
mint authority; App context is independently retained as described below.

Propose additive API **1.10.0** for this one method/capability plus the optional
specialized settled-refusal detail below. Keep database-schema15 and frozen join
registry/schema/DTO meanings. It adds one method; candidate127 is arithmetic, not
support. Require genuine InitializeParams.api_version and plugin API major1,
minor>=10, negotiated/registered preview/join/chats.get identities and literal true
group.join_by_link.preview/group.join_by_link/chat.get. Pin handler, capability,
handshake and original sender metadata. Old1.9, missing/truthy caps or lookalike
version fields leave this feature unavailable without disabling older features.

## Original raw request IDs and tracked response settlement

Add the join raw boundary before generic SDK map/default decoding. A new preview
or final request requires exact original `{jsonrpc,id,method,params}`, jsonrpc
"2.0", one positive signed64 integer id (not bool/float/string/null), the exact
method and its closed params. Reject duplicate members before any projection.
Before method filtering, any validation-error reply or delegation, inspect EVERY
original raw id member of every request candidate against outstanding original
join preview/final RequestContexts. Include duplicate id members and malformed
numeric aliases (integral float/exponent and bool that alias Python integer keys);
an invalid/foreign/unknown method or account cannot bypass this check. A member
named method, even with an invalid value, makes a request candidate; malformed
request envelopes cannot receive validation errors before the collision scan.
Genuine opposite-direction responses have their independent ID namespace and
pass without revoking a same-number inbound request.

A collision revokes each matching original context's future authority/proof only.
Retain the SAME `_inflight` entry, task, RequestContext and actual owner across
queued service, preflight, sender publication/receive, postreads, response writing
and its finally cleanup. Do not send an early/second response, replace the entry,
cancel the actual sender/task or drop job/lock/drain ownership. A queued original
must observe revocation before work/publication; possible dispatched work remains
unknown until genuine settlement. The original task alone completes its reply and
cleanup; a response already being written cannot mint new authority.

Compose this scan with the existing creation/photo raw hooks: all original ID
candidates must reach the outstanding join AND creation/photo collision checks
before any wrapper filters, replies or delegates. The same rule covers another
feature arriving with an outstanding join ID and a join request arriving with an
outstanding creation/photo ID, including multiple matched IDs in one malformed
frame. Preserve each family's original owner and independent opposite-direction
responses; reuse raw mechanics without borrowing creation/photo authority.

Host observes original raw frames before generic Value/ErrorObject decoding for
ALL live Pending and retained late/drain join records. Inspect every original id
candidate, including duplicate/alias forms, so map collapse cannot hide a tracked
ID. Pure opposite-direction plugin requests use an independent namespace and do
not cancel same-number outgoing work; method combined with result/error is a
malformed completion candidate. A tracked completion requires a duplicate-free
bounded exact `{jsonrpc,id,result}` or `{jsonrpc,id,error}` envelope, jsonrpc "2.0"
and the original strict integer ID. Check the original published wire ID, method,
account/plugin/connection/run/handshake/capability identity and SAME Pending/owned
drain record, never a payload owner or replacement Pending. Apply the exact
preview coherence decoder or final success decoder for that original method.

Generic tracked errors also require original raw unique members at every nested
object, required strict integer error.code, bounded safe string message, required
structured nonnull data.code, a known existing string code and its exact outer
numeric code agreement. Missing/null data or code, unknown fallback codes,
incoherent numeric/string pairs, duplicate nested members or conflicting result/
error/detail cannot settle tracked join work, even
when a generic decoder would accept them. Ordinary open error extras remain open;
group_join, if present, must satisfy the closed matcher and belong to the tracked
final method. A coherent generic error can settle actual original work but grants
no positive refusal evidence or retry.

Malformed correlated live OR late frames revoke adoption, signal cancellation
and retain original work/ownership; never call finish or release charges on such
a frame. A later frame cannot restore revoked authority or heal an unknown
receipt. Actual original response settlement or genuinely observed owned process
exit, together with all retained sender/read/callback/worker settlement, releases
work. Bare EOF/waiter loss is insufficient; owned process exit can release work
but never produce positive Refused evidence. The specialized refusal path below
adds its stricter provenance requirements to these common response checks.

## Original observation, private proof and lifetime

Account scope starts before any Thread exists. App captures original persisted
enabled AccountRow identity/birth/plugin, AccountStorageObservation/binding,
genuine host self **ID**, safe account label, original client/run/connection/
handshake/API/capability/method identities and immutable values. No fake Thread,
cached title, selected conversation, link/account DTO or replacement row supplies
ownership. Native separately owns actual client/sender/request/work identity and
fresh full self User ID **and access hash**, from one raw GetUsers(InputUserSelf),
is_self=true, nonmin/nondeleted/nonbot, matching original host self ID. App/Host
do not receive native self/peer hashes and cannot attest them.

Under the existing account guard, preview performs that fresh self read, ONE raw
CheckChatInvite(exact original hash), then ONE GetFullChannel for the Peek's exact
InputChannel ID/hash. Successful genuine Full is an explicit prerequisite: Peek
anonymous history access is not a promise that Full will succeed. No history,
avatar, member list, dialog/contact scan or username resolution is attempted.

Actionable Peek requires exact received nonmin tl.Channel: positive signed64 ID,
original nonzero signed64 access_hash, megagroup=true,broadcast=false,left=true;
creator/admin rights absent, forum/gigagroup/monoforum/has_link/has_geo/join_request
false; no username/usernames, linked community/monoforum, restriction,
subscription/pricing/payment, scam/fake or contradictory classification. Full is
exact messages.ChatFull with ChannelFull same ID and exactly one corresponding
full Channel of that ID/hash/kind, linked_chat_id/location/migration absent and
coherent flags/settings/about. Missing linked data in a failed/partial Full never
means unlinked. Validate all used optional presence and strict pinned flags,
identity, title/about/photo descriptor/rights/default-rights/TTL/slow-mode facts;
snapshot detached scalars, never mutable TL references. Store no exported invite
from Full; redact/discard that sub-observation before any App projection or cache.

Already is observation only: the same private ordinary supergroup profile except
left=false, plus genuinely fresh GetParticipant(original InputChannel,
InputPeerSelf) yielding a complete unique matching original self participant in
the original channel. Ordinary ChannelParticipant or ChannelParticipantSelf
without subscription is supported; admin/creator/banned/left/unknown constructors
are unavailable in this slice. No generic RPC error establishes membership or
nonmembership. Already produces no join result, mutation context or adoption/Open
claim. The UI says already a member; existing ordinary navigation remains separate.

Native keeps one original account join proof bound to exact raw URL/hash, Peek
constructor/target/hash, original expiry, Full/self/settings/classification and
owner metadata. Frozen final input carries no token: final must match and consume
that exact live proof; equal caller JSON alone is insufficient. App independently
retains opaque review context/revision, original intent, safe projection and its
own owner/deadline. Never derive one layer's authority from the other's DTO.

Join is the ELEVENTH family in the SAME combined64 group proof/safe receipt
ledgers: metadata, slow mode, invite links, default permissions, invitation, ban,
administrator, join requests, photo removal/upload, creation, joining. Count,
prune/token-collision/revoke/close/cleanup cover every variant, including choices,
cursors/pairs/photo/creation. No extra64, live-proof eviction or pending/unknown
receipt eviction. Reserve a complete safe attempt receipt and Open token before
admitting final work; capacity refusal precedes remote work.

Bound each native self/invite/Full/participant/ACK envelope to1MiB, auxiliary
chats/users to256 each, ACK updates to512, safe title/about to32KiB each and each
App review/result to128KiB. Validate all objects in bounds before selecting the
unique target; no truncation, pagination/fanout or partial proof. Strict native
integers/dates/booleans/optional presence follow pinned constructors, never
bool-as-int/coercion. Safe human text is nonblank where required, valid Unicode
without control/NUL/unpaired surrogate or existing unsafe bidi controls; empty
about remains valid. Photo descriptors are evidence only, never downloaded.

Use the SAME actual4 App settings jobs, nonwaiting account lane, native4/plugin
pool/account sync_lock, storage binding and shutdown drain. No review-time slot,
lock or filesystem/FD lease and no new join pool. Account-scope preview/final uses
no invented thread lock. Once the real reviewed ID exists, local canonical read/
adoption/Open acquires account lane then that exact whole-thread coordination;
no reverse lock order or cycle. It remains an account job until actual settlement.

Every existing authority-producing group/settings/contacts choice read or write
listed in ADR0069 invalidates all ELEVEN families before replacement, including
failed reads. New preview/final invalidates those same siblings; final consumes
its original proof before sibling invalidation. Extend UI chatSettingsWork and
capability fingerprints. members.list remains observation-only. Explicit refresh,
link edits, account/target/run/support changes and expiry close the immutable
review; failed refresh does not restore authority. Harmless unrelated drafts and
safe uncertain receipts survive.

App review expires at ORIGINAL preview admission+60s, before await/lock wait.
App final/read/adoption bound is min(original App review expiry, final admission
+60s). Native independently fixes proof at ORIGINAL preview admission+60s and
final at min(that expiry, Native final admission+60s), before awaits. Peek.expires
is a received UTC expiry, not a monotonic renewal: require a genuine native receipt
time, strictly future expiry, and clamp Native proof to its original monotonic
remaining interval too. Reject uncertain/expired clocks; recheck absolute expiry
before sending. A newer Peek expiry never extends an old proof. Host registry60s
is its separate waiter bound. No cross-process shared clock/deadline attestation
is claimed; frozen final carries no deadline. Native admitted work may still send
within its own bound after earlier App expiry. App then stays unknown, adopts
nothing late and retains drain ownership; cancellation is not a send veto unless
the original Native guard actually observes it before publication.

Recheck ORIGINAL owner/self/run/storage around EVERY await, sender publication,
read/adoption and owned DB operation. Stop/reconnect/remove/recreate/self ID or
hash/capability/method/API/storage loss revokes and drains, never recaptures current
owner. Retain lane/jobs/binding through actual original sender, RPC, read/DB worker
and callback settlement despite timeout/disconnect/caller loss. Outer completion,
cancelled waiter or bare EOF cannot release retained late work or mint settlement.
Each layer vetoes its own future sends/adoption after expiry; no late evidence
upgrades a receipt already unknown. Cold restart restores no proof/job or replay.

## One import, exact acknowledgement and genuine new readback

Final redoes fresh self+CheckChatInvite+GetFullChannel under the same retained
guard. Require the exact original actionable Peek, same ID/hash, safe title/about,
photo descriptor, peer classification/rights/known settings and link bytes; original
Peek must remain unexpired. Fresh expiry must be valid; it does not renew authority.
Ignore strictly validated mutable member/read/online/PTS counters in drift equality.
Changed metadata, Already, ordinary preview, expired/revoked/invalid link or failed
Full refuses before import; never re-review or redirect inside submission.

Send EXACTLY ONE original raw ImportChatInviteRequest(hash=ORIGINAL extracted hash).
Pin Telethon1.46.0/layer233 serializer and original raw MTProtoSender send/receive
with request-local received holder; request_retries=0,connection_retries=0,
auto_reconnect=false,flood_sleep_threshold=0. Reuse neutral proven sender mechanics,
never another feature's permission. Do not use client.__call__, join helpers,
entity-cache mutation, retry/flood sleep/DC migration/reconnect, JoinChannel,
bot/WebView opening, payment, invitation, send, leave, repair, rollback, outbox or
restart replay. Each original read uses the same genuine sender-settlement rules.

New-join ACK is ONLY original received exact ChatInviteJoinResultOk with bounded
Updates/UpdatesCombined, one unique supported target Channel of original ID/hash,
left=false and unchanged reviewed classification/title. Validate strict vectors,
dates/seq/PTS/auxiliary identities and reject foreign/duplicate/conflicting targets.
Require a unique exact target self-join service witness: UpdateNewChannelMessage
with MessageService to original PeerChannel, from_id original PeerUser(self),
MessageActionChatJoinedByLink and valid inviter_id. Other well-shaped updates
grant no ingestion or member authority. Bare Updates, bool/dict/truthy/short/
TooLong, WebView, missing witness, foreign target or unsupported form is unknown
after possible dispatch, even if a real join occurred. Do not ingest raw own
updates/messages/users or infer success from a cache change.

After ACK, issue genuinely NEW raw self, CheckChatInvite, GetFullChannel and
GetParticipant(InputPeerSelf) reads; reuse no preflight future/object. Require
CheckChatInviteAlready with exact original supported full Channel ID/hash,
left=false; exact Full with unchanged title/about/photo/classification/known
settings; original fresh self ID/hash; and complete unique matching
ChannelParticipantSelf, via_request=false, original self ID, valid inviter/date,
no subscription/rank. Missing/failed/foreign/malformed reads are unknown. No
membership roster, dialog pagination, request polling or fallback is needed.
This narrow response subset may remain unknown when Telegram successfully joins;
later equal membership cannot repair its missing original evidence.

After ALL original Native jobs actually settle, supported Native success is EXACT
`{chat_id:ORIGINAL canonical marked PeerChannel ID,pending:false}`; App profile
decoder requires both keys and no extras. No old result/Already/cache/equal state
can stand in for original ACK+new readback+settlement. pending=true, absent/null
chat_id or malformed success cannot become joined in this profile.

There is no Telegram CAS/idempotency/sole-causation guarantee. The invite's hidden
limits/approval requirements can change after preflight; same URL and same visible
facts do not prove an immutable link incarnation. The server may revoke/expire or
change requirements before dispatch, and another session may join/leave/change the
group between observations. Exact hash sends to the reviewed invitation, not an
atomic expected-target conditional import. Never switch target, compensate or
infer earlier outcome from a later successful read. Readback describes its moment.

## Original settled refusal; all uncertain attempts stay unknown

Add an OPTIONAL, join-specific open ErrorData extra with strict closed matcher:

```text
error.data.group_join EXACT {
  version:1,outcome:"not_performed",
  basis:"not_dispatched"|"telegram_rejected",retry_safe:false
}
```

All keys required; no extras/duplicates/null/coercion/unknown version. Specialized
error object EXACT `{code,message,data}`, data EXACT `{code,group_join}`, safe fixed
message, strict existing numeric/string code agreement. not_dispatched permits
only INVALID_PARAMS/NOT_SUPPORTED/AUTH_REQUIRED/UNAVAILABLE; telegram_rejected
only INVALID_PARAMS/FORBIDDEN. Globally open errors stay open; this positive
refusal matcher alone is closed. No unrelated error/null policy changes.

Native not_dispatched requires the genuine original group.join_by_link RequestContext,
a terminal refusal before original ImportChatInvite publication and **all** admitted
native work fully settled. telegram_rejected requires exact original raw sender
receipt of INVITE_HASH_EMPTY/INVITE_HASH_INVALID/INVITE_HASH_EXPIRED/CHANNELS_TOO_MUCH,
with no other import and all work actually settled. Preserve raw provenance before
translation. These document rejection; they do not prove the account is currently
not a member. USER_ALREADY_PARTICIPANT, INVITE_REQUEST_SENT, payment/WebView/gate,
generic/private/translated errors, server500, timeout/cancel/migration or failed
postread do not qualify after possible dispatch. No retry follows any refusal.

Host recognizes detail only from its actual pending tracked join wire ID/method,
original account/plugin/connection/run/handshake/caps and genuine received error
frame, retaining request/drain ownership until real response/EOF and actual
settlement. A private nonserialized settled-join-refusal variant may reach App;
generic Rpc/errors, forged DTO/detail, payload IDs, equal errors, creation/photo
settled variants, local timeout or bare EOF cannot manufacture it. App adopts only
that original evidence while same owner/attempt/App deadline still permits and
after ALL Host/Native/App/read/DB workers genuinely settle. No DB adoption occurs
on this path. Both App transports normalize strictly to:

```text
{ok:false,error:{code:"unavailable",message:"This action did not join the group.",
 retrySafe:false,groupJoin:{version:1,outcome:"not_performed",
 basis:"not_dispatched"|"telegram_rejected",retrySafe:false}}}
```

UI uses the private validated classification, not arbitrary thrown objects or
code/message matching. Every other failure after attempt admission is EXACT:

```text
{ok:false,error:{code:"unavailable",
 message:"Joining may have occurred or a request may have been sent. This action is not retried.",
 outcomeUnknown:true,retrySafe:false}}
```

No groupJoin detail on unknown. Pending original work still owns drain/slots.
Unexpected original INVITE_REQUEST_SENT may add only a safe local notice that
Telegram reported a request, membership is unconfirmed; never “request accepted”,
joined/refused status, a normal retry or Open. Pure local validation before attempt
admission can return ordinary input failure without an attempted receipt; it cannot
forge settled Native refusal. Late results never heal unknown.

## Canonical local adoption and original-row Open

Only after strict Native new-join success and settlement, App makes ONE canonical
targeted ordinary chats.get under SAME original account/storage/run job and
remaining App deadline. Require exact original canonical ID/supergroup kind/fresh
reviewed title/coherent supported observations. This is separate from native
confirmation and creates no mutation proof. Do not use the settings App reader
requiring an existing row, sync-all or ACK-generated fake Conversation.

Use the existing normal Core ingestion/change bus, extended only as necessary to
condition an absent-row insert under original enabled AccountRow birth/plugin/
storage and exact real whole-thread coordination. One transaction verifies row
absence immediately before application; no unrestricted upsert/overwrite. Capture
actual inserted row ID/birth/kind. Existing-row collision or concurrent ordinary
event insertion is unknown local completion; equal ID/title/member state does not
adopt that row as this attempt's original insertion. App preview should expose a
known existing-row collision as unavailable before import when it can check it;
still enforce transactional absence. Preserve unrelated rows/data and apply normal
Conversation validation/redaction, discarding bearer invite ext before storage.

Return acknowledged only after exact inserted-row/owner/deadline checks. Reserve
opaque openContext in the SAME receipt before final admission; attach the actual
original metadata-only row handle only on confirmed conditional ingestion. Every
receipt Open, including first navigation, calls the pure App same-row check below
under original account lane then exact whole-thread coordination. After ordinary
navigation preparation and immediately before selection, verify the original row
ID/birth/kind/account/storage/run; never reconstruct from Thread/ID/equal title or
recapture a replacement row. The UI's normal navigation route must retain this
check across awaited preparation, so no unchecked gap follows it.

Open invokes no Native read/import/mutation, no outbox/message/read-receipt or
receipt upgrade. A navigation failure after acknowledged ingestion keeps joined
acknowledgement and offers only Open for this same live original row. Replaced/
removed row, lost owner, unknown/refused/evicted receipt or foreign token refuses
Open locally. No token/row handle survives cold recovery or gains authority on
reconnect. Independent sync may later discover membership, but cannot attach it
to or resolve an unknown attempt. No separate DB schema/journal is added.

## Exact App contract and small RU/EN flow

```ts
type GroupJoinReview={accountId:string;context:string|null;chatId:string|null;
 title:string|null;about:string|null;kind:"supergroup"|null;
 state:"eligible"|"alreadyMember"|"unavailable";canJoin:boolean};
reviewGroupJoin({accountId:string,link:string}):Promise<GroupJoinReview>;
joinGroupByLink({accountId:string,context:string}):Promise<{thread:Thread;openContext:string}>;
openJoinedGroup({accountId:string,openContext:string}):Promise<{thread:Thread}>;
```

Every param/result is an EXACT closed required-field object on BOTH typed/JSON
transports, including nulls. topicId=null in returned normal Thread. review result
has exactly eight required fields, accountId is the retained original account,
and state/controls/facts/context follow the complete native→App matrix above.
Preserve every raw null and exact state spelling; the review has no link echo.
Final obtains native link/account from immutable App review, no UI chatId/title/
pending override. Both adapters strictly decode success and specialized failure,
preserve actual unknown semantics, and mark final
nonreplayable. No generic literal-null setter decoder accepts its object result.

Entry “Join by invite link” / “Вступить по приглашению” chooses the original account
and lets the user type/paste one link. No automatic clipboard read. Explicit
“Review invitation” / “Проверить приглашение” performs the pure preview. Show safe
captured account label, exact fresh title/about as literal wrapping text and
“Private group” / “Закрытая группа”; no raw IDs/hash/native payload or media fetch.
Show the exact entered link as selectable plain text during review, without anchor,
automatic copy/open/share/unfurl. Explain “Telegram may require approval. A sent
request does not mean you have joined.” / “Telegram может потребовать одобрение.
Отправленная заявка не означает вступление.” Review is immutable and separately
named “Join group” / “Вступить в группу”; Cancel/Отмена is initially focused.
No submit on Enter in the draft, opening/preview completion/remount/refresh.

Already copy: “You are already a member. No join was sent.” / “Вы уже участник.
Команда вступления не отправлялась.” No Join; no claim that this preview performed
the join. ID-less/request/paid/public/unsupported previews say this invitation
cannot be used here, without suggesting the link is invalid or has no members.
Joined copy: “Telegram acknowledged joining; a fresh check confirmed membership.” /
“Telegram подтвердил вступление; новая проверка подтвердила участие.” Unknown copy:
“Joining may have occurred or a request may have been sent. This action is not
retried.” / “Возможно, вы вступили или была отправлена заявка. Действие не повторяется.”
Refused copy describes only this action, never an assertion of nonmembership.

Close review and clear secret input/proof on edit/refresh/expiry/account/run/support
loss or unmount; preserve unrelated message/file/contact/group-setting drafts.
Secret URL/hash exists only in current bounded mounted draft/review, in-flight
payload and original Native/App proof/job. Human review deadline never renews it.
After consumption, retain it only in actual work until original settlement; clear
references then. No durable plaintext, hashes/fingerprints, cache/DB/account/ext/
bus/history/backup/export, clipboard write, console/analytics/debug/traces/RPC/error
payload logging or diagnostic dumps. Redact preview/join params, raw Check/Import
hash and secret-bearing malformed results/errors; use fixed safe codes/messages.
Memory-reference cleanup is not zeroization or control of external core dumps.

The SAME combined64 CoreClient group ledger retains safe immutable attempt ID,
account label/reviewed title/operation(join)/pending|acknowledged|refused|unknown,
safe notice and acknowledged opaque Open handle only. No link/hash/about/native
ACK/self/account observations in receipts. Pending disables duplicate/account
mutations until ACTUAL settlement; pending/unknown survive navigation/filter/row
recycling/remount/A→B→A/reconnect, never evicted for space. Only acknowledged/refused
may be evicted. Unknown history stays unknown after fresh reads; no retry/leave/
repair/poll/rollback offered. A different deliberate action requires existing
separate-new-action acknowledgement and fresh link entry/review, warns membership
or request may already exist, and grants no reuse of the consumed proof. RU/EN
keyboard/Escape/focus restoration, desktop/375px hit areas and long literal labels
are required. Cold restart provides no durable receipt recovery/replay promise.

## Focused acceptance after root review

Source-only contract gate now; these synthetic boundary checks belong to later
coherent implementation/cloud verification, not local execution:

* Frozen required/optional absent/null semantics unchanged; raw duplicate/extra
  keys, literal URL bounds/syntax, no normalization, pure required-null preview
  both transports, every allowed matrix row and unavailable title/about null
  combination, exact already_member→alreadyMember mapping, false eligible/true
  Already/partial facts/unknown state rejection, old1.9/caps/handler mismatch and
  closed App decoders. No secret leaks through malformed errors, caches/DB/ledger/
  logs or rendered active links.
* Raw request-ID collisions for preview/final while queued, preflight, sender,
  postread and held response-write/finally cleanup; duplicate IDs, numeric aliases,
  wrong/invalid/foreign method/account and both cross-feature creation/photo
  directions. Same original `_inflight`/Context/task/owner, no early/second reply,
  no new publication after revocation, actual work retained; all matching IDs
  inspected. Genuine opposite-direction same-number responses/requests survive.
  Host original raw live AND late response validation covers duplicate/alias IDs,
  mixed envelopes, wrong Pending/owner/method, malformed result and generic errors
  with absent/null/unknown/incoherent codes or nested duplicates. Malformed frames
  cancel+retain, never finish; later frames cannot heal unknown. Coherent generic
  errors and owned process exit release settled work without positive Refused.
* Actual pinned Check/Import bytes and received source types: Ok wraps rich
  Updates, bare legacy Updates/WebView/short/foreign/missing self-join witness
  unknown; exactly one import and zero helper/retry/JoinChannel/send/leave/rollback.
  Ordinary ID-less, Already, Peek, expired/revoked, paid/gated/public/forum/broadcast
  constructors; genuine Full failure never grants authority or nonmembership.
* Original Native-only self/peer hashes and App host self ID, run/sender/context/
  account/storage birth around awaits; drift and absolute Peek expiry; exact
  preflight/proof consumption. Genuine NEW Already/Full/self-participant readback
  required; raw USER_ALREADY_PARTICIPANT/equal current state cannot confirm join.
  INVITE_REQUEST_SENT/pendingtrue never approval or normal joined success.
* Eleven-family combined64 invalidation/count/collision/cleanup BOTH directions,
  actual4 shared jobs/account lane; no fake thread/review lock lease. Delayed
  Native admission beyond earlier App expiry, independent60s and Peek clamp,
  held sender/read/DB worker through timeout/stop/EOF/cancel, no late adoption,
  replacement owner, slot release or unknown upgrade before actual settlement.
* Optional closed refusal/code pairs, genuine original request response/private
  evidence and settled raw allowlist; forged/generic/wrong method/creation/photo/
  late/draining refusals cannot prove no action. Joined ACK/postread failures and
  hidden link-setting races remain unknown/nonretryable.
* Strict canonical targeted Conversation, conditional absent-row transaction/bus,
  concurrent event/existing-row/storage birth collision; genuine original row
  checked AFTER ordinary navigation preparation on every Open. Row replacement
  refuses Open; local navigation failure keeps acknowledged receipt. No arbitrary
  upsert/target search/fake messages/optimistic state/unrelated DB edits.
* Immutable account/link/review, literal labels, busy/Already/unavailable states,
  history remount/A→B→A/unknown retention, separate-new-action acknowledgement,
  both transport nonreplayability, keyboard/focus/hit areas/geometry.

Exactly six FIRST changed-surface captures once, synthetic links/accounts only:
RU desktop form/review; EN desktop review; RU375 review; EN375 form/review. Behavior
fixtures cover unavailable/Already, held pending, unknown/request-reported notice,
joined same-row Open and row collision. Inspect these surfaces and concrete
failures, then one combined same-source Actions Verify gate. No count promotion
before actual cloud evidence. This proposal performs no local app/SDK/Telethon
imports, runtime/tests/builds/tsc/browser/dependencies, live messenger/account
actions, push/publish or legacy/data/VPN/power/display changes.
