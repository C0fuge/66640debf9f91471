# ADR0066: original-owned selected group join-request answers

Accepted 2026-12-02 after one focused root contract review, before protocol or
feature builders. Base `6307bfc24d3e682956767eae09498e1cf4699345` tracks this source-only
contract from verified main `f45046c` (App104/native91,123 core-to-plugin methods,
API1.6/database-schema15, Verify46751386437, public eb76fe0). The owner explicitly
resumed feature work. This contract changes no runtime or verified counts.

Root explicitly accepts the narrow current-actor-owned existing permanent
request-gated invite subset and the honest RPC-acknowledgement plus observed
post-state boundary below. Decline has no promised unique target event; it cannot
prove sole causation against withdrawal/concurrent administrators or identical
same-second re-requests. Approval adds the new self-approved same-link importer
and targeted ordinary membership. No disappearance-only success, invented event,
CAS or stronger causal claim is accepted. The additive API1.7 pure preview is an
accepted prerequisite; its implementation and focused review precede builders.

View existing pending join requests and approve or decline ONE explicitly selected
ordinary user in an existing whole private unlinked ordinary supergroup, including
a forum parent. Actionable requests must be freshly proven to belong to the
current actor's existing permanent request-gated invite, as specified below.
Other requests may be viewed without action authority. No basic/migrated/public/
broadcast/giga/mono/community groups, topic targets, linked peers, invite creation
or management, batches, ordinary invitations, ban/removal fallback, contact writes
or messaging are included. Threads remain separate per platform.

## Frozen seam, primary evidence and the evidence boundary

Keep these existing signatures, DTO meanings, boolean `join_requests` capability
and60s timeouts unchanged:

```text
join_requests.list({account_id,chat_id,limit,cursor?})
  -> {requests:JoinRequest[],next_cursor?}
JoinRequest = {user:Contact,requested_at?:Timestamp|null,about?:string|null}
join_requests.answer({account_id,chat_id,user_id,approve:boolean}) -> Empty
```

The supported native handler subset validates raw input more narrowly; it does
not amend these open frozen schemas. List pages and Contact fields are
observations, never later write authority. Timestamp remains RFC3339, not Unix
milliseconds. Confirmed native answer is literal `{}`.

Actual pinned Telethon1.46.0/layer233 TL and generated source establish:

```text
messages.GetChatInviteImportersRequest#df04dd4e(
  peer:InputPeer,offset_date:int,offset_user:InputUser,limit:int,
  requested:flags.0?true,subscription_expired:flags.3?true,
  link:flags.1?string,q:flags.2?string) -> messages.ChatInviteImporters
messages.ChatInviteImporters#81b6b00a(count:int,importers:Vector<ChatInviteImporter>,
  users:Vector<User>)
ChatInviteImporter#8c5adfd9(requested?,via_chatlist?,user_id:long,date:int,
  about?:string,approved_by?:long)
messages.HideChatJoinRequestRequest#7fe7e815(
  peer:InputPeer,user_id:InputUser,approved:flags.0?true) -> Updates
messages.GetExportedChatInviteRequest#73746f5c(peer:InputPeer,link:string)
  -> messages.ExportedChatInvite
ChatInviteExported#a22cbd96(revoked?,permanent?,request_needed?,link,admin_id,date,
  start_date?,expire_date?,usage_limit?,usage?,requested?,title?,
  subscription_pricing?,subscription_expired?)
```

[GetChatInviteImporters](https://core.telegram.org/method/messages.getChatInviteImporters)
selects pending requests with requested=true and supports a link filter; q cannot
be combined with link. Its real continuation uses date AND InputUser, not numeric
offset, page number, username or a fabricated request ID.
[Importer](https://core.telegram.org/constructor/chatInviteImporter) has no link or
request-incarnation ID: about is the requesting user's bio, approved_by identifies
an approving administrator, and via_chatlist denotes a folder-link join.
[Join requests](https://core.telegram.org/api/invites#join-requests) distinguishes
approval/dismissal from direct invitation. A pending counter or recent-requester
vector does not identify a request's source or prove its presence/absence.

[HideChatJoinRequest](https://core.telegram.org/method/messages.hideChatJoinRequest)
acknowledges through Updates; its documented missing/already-handled and
already-participant errors are refusals. It does NOT promise a particular
participant event, a decline event, a request-ID echo or CAS.
[GetExportedChatInvite](https://core.telegram.org/method/messages.getExportedChatInvite)
is a pure read of an existing link and may report replacement. No export/edit is
needed to observe it. The [invite constructor](https://core.telegram.org/constructor/chatInviteExported)
separates immutable link/owner/creation facts, gate/configuration and usage counters.

Pinned Desktop `c263e5aaf90b30ae928c9d053296b569165cdc75`
[request paging](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/peers/edit_peer_requests_box.cpp#L361)
advances from the last actual importer date/user and waits for an EMPTY page to
declare exhaustion. Its [answer path](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_invite_links.cpp#L457)
sends exactly HideChatJoinRequest with the approved bit set or omitted, then uses
the RPC completion, applies Updates and updates caches. It even notes that an
aggregate request list may not reveal the link used. Adopt its raw method and
paging distinction, not optimistic cache/count changes, bulk flow or ingestion.
Its [invite authority](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L313)
uses creator or InviteByLinkOrAdd. This slice additionally verifies the exact
targeted current-self administrator and server read/write authorization.

Exact primary copies, original URLs, version and SHA256 provenance are retained
in the private join-requests batch `primary/provenance.json`, including verified
copies of the prior admin batch's pinned TL/types and the actual generated
messages requests/results. Pinned source wins over a differing live docs layer.
No private paths, real account observations or credentials belong in this ADR.

## Explicit pure preview and protocol prerequisite

Neither the frozen list nor chats.get/contacts.info can provide selected
group/user/request evidence. Add exactly ONE pure method
`join_requests.preview_answer`, boolean capability `join_requests.preview`, also
requiring `join_requests`, timeout60s. This is an accepted API1.7.0 amendment:
124 core-to-plugin methods plus the same two host services; database schema15.
Root has accepted this amendment; review the coherent schema, registry,
maintained SDKs, host/null handling and negotiation foundation BEFORE dependent
builders. This document does not implement that foundation.

```text
params EXACT {account_id,chat_id,user_id}
result EXACT {chat_id,user_id,title,user_label,kind,state,requested_at,about,
              can_approve,can_decline}
title,user_label,about: string|null
kind: "supergroup"|null
state: "pending"|"already_member"|"unavailable"
requested_at: Timestamp|null
can_approve,can_decline: boolean
```

All fields required; additionalProperties=false on these new objects. Add narrow
x-wire-preserve-null annotations for EVERY nullable result field and verify
nested/typed wrapper round trips. Do not change old DTO null policies. pending
means an actual fresh aggregate pending importer was observed; it alone is not
action authority. Both booleans are true only for the complete supported pair,
safe fresh labels/date and actual proof capacity; otherwise BOTH false with no
native proof. This slice offers both operations or neither. An ordinary existing
member is already_member with no action; unsupported/missing/request-not-found
forms are unavailable. Known safe fresh labels/request fields may remain
read-only. A malformed/foreign/failed read is an error, never synthetic absence.
No link, hash, importer flags, raw constructor or proof token enters this result.

Activation requires actual InitializeParams.api_version major1/minor>=7,
compatible advertised version, all THREE actually registered/negotiated methods,
both exact boolean capabilities and the original enabled connected nonreconnecting
account/plugin run in native/App/UI. Advertise this new bounded implementation's
join-request capabilities only on that run. Existing API1.6 features retain their
behavior; no hidden getter params, ext authority, q-as-ID search, equality/dry-run
answer, mutation probe or use of invite/ban/admin proofs is allowed.

## Read-only aggregate paging and explicit selection

Native list accepts EXACT raw account_id/chat_id/limit and optional cursor only;
limit is a strict integer1..32, never bool/coerced. Absent/null cursor starts a
fresh aggregate read. Each page freshly validates the scoped group and full
current self/targeted self-admin authority below, without a selected-user read
or source-link requirement. This issues no native answer proof. Call
requested=true, subscription_expired/link/q absent,
original InputPeerChannel, offset_date=0,offset_user=InputUserEmpty initially.
Continue only from the last validated actual importer date AND that user's
complete original InputUser ID/hash. Never encode a fabricated offset into the
frozen cursor. Validate exact ChatInviteImporters, nonnegative strict32-bit count,
bounded vectors, importer/user matching, valid dates and distinct positive IDs.
Map only actual requested=true records; mixed/nonpending or duplicate/foreign
rows are errors, never silently filtered into an authoritative empty page.

For every nonempty page, even shorter than limit, issue an opaque next_cursor;
only an actual successful empty page ends this traversal. Count never substitutes
for that tail. Cursor retains the original account/storage/run/self/caps/group
identity/hash, original read-start expiry, fixed limit, last date/InputUser and
seen IDs, with one-use validation before the next read. It contains no caller
chosen native anchors and is neither a bearer link nor write authority. Consume
the selected cursor at admission before invalidating siblings, retaining its
detached observation only for that job. Reject wrong/expired/replayed/foreign
cursors without network reads. Maximum traversal256 distinct rows and9 calls
(at most8 nonempty pages plus empty tail); reaching the bound while more data
remains is an explicit bounded-read failure, never an exhausted-list success.
No auto paging.

The original admission60s includes the entire cursor chain; each page is a new
actual guarded job without renewing it. Concurrent arrivals/removals can make
pages skip/repeat or cease to match; reject repeats/nonprogress and offer a
deliberate refresh. The list is no atomic snapshot and page absence proves
nothing about membership or a later answer. A failed tail is not exhaustion.

Project only safe Contact name/username and literal pending date/about. Do not
project phone, presence, bio from unrelated UserFull fields, avatars, raw ext or
native objects. A complete named ordinary nonself/nonbot/nondeleted User is
needed for a selectable row; unsupported rows may show a safe unavailable label
without allowing Check (App userLabel=null). Selectability requires native
ordinary-user evidence and explicit Contact.is_bot=false,is_deleted=false,
selected ID different from fresh self, a safe nonblank label and valid date;
missing DTO flags mean unknown, never false. Preserve the frozen JoinRequest.about
meaning: literal request bio, not an operator note or invitation text. No HTML/Markdown/link
activation, URL previews or interpretation of instructions inside this text.

App retains one opaque selectionContext for the exact displayed page's immutable
selectable IDs/labels/date/about and original account/group/run/storage identity.
It is a bounded choice observation, not native authority. Selecting ONE returned
row then explicitly pressing Check invokes the preview; foreign/unlisted or
changed selectionContext fails before that call. No automatic first row,
multiselect, arbitrary ID input, profile navigation or selection side effect.
Next page/refresh clears selection/review; lists/pages never dispatch answers.

## Fresh supported group, actor, user and request provenance

Reuse ADR0064/0065's exact whole-group identity/liveness predicate and comparison
machinery, with a deliberate change: pending requests are EXPECTED here. Do not
reuse the old requests_pending==0/join_request exclusion as this feature's gate.
Require original persisted same-account conversation, topicId=null, marked ID,
positive channel ID and original nonzero signed64 hash, exact InputPeerChannel /
InputChannel and coherent messages.ChatFull/ChannelFull plus unique complete
Channel. Require megagroup=true,broadcast=false, no public/active username,
has_link=false and complete linked_chat_id absent, no migration/subscription/
unsupported peer classification. Forum parent is allowed. Refuse min/empty/
forbidden/left/basic/DM/self/user/bot or implicit topic/linked-parent following.
Validate Channel's own fields; do not read basic-Chat-only deactivated on Channel.

Within ONE shared guarded job freshly obtain full get_me(), exact group Full,
users.GetFullUser for the selected user, targeted channels.GetParticipant for
self and target, and the bounded request/link observations below. Self must be a
complete nonmin/nondeleted User,self=true, exact authenticated host ID AND
original nonzero signed64 hash. Require coherent Channel.creator=true plus exact
self ChannelParticipantCreator, OR creator=false plus exact self
ChannelParticipantAdmin,self=true,invite_users=true. Channel.admin_rights must
cohere with targeted self rights (creator absent or equal); Channel.banned_rights
must be absent. Preserve the entire received self mask/role/date/rank and all
other facts, using existing production admin/banned mask provenance. Ordinary
membership, default invite permission, another admin bit or a successful list
read confers no write authority. Server authorization remains final.

Selected user must be one fresh complete ordinary nonbot/nonself/nondeleted/
nonmin User, exact positive selected ID AND original nonzero signed64 hash,
matching InputPeerUser/InputUser and UserFull.id plus unique coherent auxiliary
User. Require safe nonblank fresh human label and UserFull.blocked=false;
contact status may be false. Do not inherit invite's contact-only gate. Compare
names/username, contact/mutual flags and blocked/classification without modifying
contacts. Before action, genuine targeted USER_NOT_PARTICIPANT from that EXACT
request, or an exact ChannelParticipantLeft(PeerUser(selected)), proves the
supported absence. Banned/restricted/left-with-ban/admin/creator/self/subscribed/
ranked/unknown participant forms never become absence. Ordinary existing member
refuses; no invitation, unban or removal repair follows.

The actionable provenance subset is explicit and deliberately narrower than the
aggregate list:

1. Full.exported_invite must be a complete ChatInviteExported with permanent=true,
   request_needed=true,revoked=false,admin_id=self, valid creation date, literal
   safe existing link; expiry/usage_limit/subscription_pricing/subscription_expired
   absent. start_date/title presence and validated values are retained; validate
   any present usage/requested counters without using them as versions. The link
   must satisfy ADR0060's bounded existing-invite grammar; do not fetch its URL.
   Require a fresh GetExportedChatInvite of that exact peer/link returning exact
   messages.ExportedChatInvite with the SAME invite identity/configuration.
   Replaced/PublicJoinRequests/foreign-owner/unsupported forms issue no proof.
   No enumerating, importing, exporting, editing, revoking or disclosing links.
2. Read aggregate requested=true AND that exact link's requested=true lists from
   zero to a genuine empty tail. Each independent scan is at most64 rows, page32,
   at most3 calls, with stable internally consistent count equal to its complete
   unique row count. Denial, oversize, partial tail or instability issues no proof.
   Find exactly one selected importer in BOTH, with exactly equal selected
   user/date/about, requested=true,via_chatlist=false,approved_by absent. Optional
   about absent versus present-empty is retained literally. This is observed
   link provenance; never invent a link property on aggregate importer records.
3. Read the SAME link's joined importers, requested/subscription_expired/q absent,
   with the same64/32/3 exhaustive bounds. Selected user must be absent BEFORE
   dispatch. A historical joined row for a reapplicant is unsupported, preventing
   an old self-approved row from being reused as new approval evidence.

Validate known constructor-specific fields as strict native types. Dates are
aware UTC whole seconds0..INT32_MAX; IDs/hashes are native ints, never bool.
Validate optional count/date/string presence; counts are observations, never a
request version. Full.requests_pending must be a valid nonnegative observation
when present, but omitted means unknown, not zero; enumeration proves the selected
request. Do not equate group aggregate counts to this one link's counters.
Preserve link identity/configuration exactly; usage/requested counters can change
and are excluded from equality predicates. Never clear a legitimate pending queue
to fit another group's feature gate. Existing invite/ban/admin gates stay intact.

Reuse existing Full invite redaction for every public consumer. Retain the link
only inside detached guarded native proof/readback work. No token, bearer URL,
raw Full/native payload, phone or request bio enters receipts or logs.

## Eighth family, shared lifetime, bounds and invalidation

Extend the SAME group family from SEVEN to EIGHT in native, App and CoreClient
ledger; combined capacity remains64, including invite choice contexts and these
page cursors/selection contexts/pair proofs. Each retained context consumes that
same budget, not an uncounted side registry. Keep independent chat-flag proofs
separate. No live authority/pending/unknown eviction to make room; at capacity
return safe read-only observations without action contexts, or refuse read/cursor
admission where no complete bounded result can be retained.

Use the SAME settings Service's4 actual App slots/nonwaiting account lane,
whole-thread lock and original AccountStorageObservation/binding; SAME actual
native4/plugin pool/account sync_lock and shutdown drain. No new request pool.
TTL60s starts at ORIGINAL list-chain admission for cursors/selectionContext and
independently at ORIGINAL preview admission for pair proof, BEFORE reads/network.
Preview consumes a still-live selectionContext; it does not extend that context.
Answer consumes exact pair proof and its deadline includes lock wait, complete
fresh preflight, one mutation and confirmation, clamped to original pair expiry.
No implicit preview at answer time, completion clock or proof renewal.

Every admitted chats.get, chats.set_flags, chats.set_auto_delete,
group.edit_title/about, group.set_slow_mode, group.invite_link,
group.set_permissions, contacts.list, members.preview_invite/members.invite,
members.preview_ban/members.ban, members.preview_admin/members.set_admin AND
join_requests.list/preview_answer/answer invalidates ALL eight account group
authorities/choice contexts BEFORE replacement, even on failure. Extend the SAME
UI chatSettingsWork, capability fingerprint, count/prune/close/revoke/cleanup.
Consume the exact continuation/selection/pair proof before sibling invalidation;
only that job may retain its detached evidence. members.list remains pure
observation work with no proof issuance; explicit refresh/selection/navigation
also clears this review. Folder contention on sync_lock grants no authority.

Capture original account/client/plugin/work/run/handshake/API/schema/capability
identity AND immutable values/methods, authenticated self ID/hash, row id/
created_at/kind, original group/user constructors/IDs/hashes and safe labels,
full classification/title/about/self-role/admin mask/restrictions, original
default-rights presence/all flags/mask/date, slow/TTL/notification settings,
selected pending importer fields, exact source-link configuration, original
targeted absence, coordination epoch and original admission time. Missing evidence
grants no proof. Do not compare unrelated participant/read/online/usage/pending
counts as equality tokens or silently adopt replacement state.

Bounds: text<=32KiB each; Full/user/participant/importer/invite/ACK envelope<=1MiB;
chats/users<=256 each; ACK updates<=512; list page<=32; App page/preview<=128KiB.
Oversize/foreign/duplicate/malformed evidence never yields partial action proof.
Received rights retain existing lossless provenance; do not claim new raw flag
fidelity from to_dict/reserialization or add request-local global decoder swaps.

Hold actual slot/lane/thread/storage binding until real settlement after caller
cancellation/timeout/disconnect. Check original ownership around EVERY await,
adoption and owned DB operation. Stop/reconnect/remove/recreate/self/caps/version/
storage/row/client loss revokes authority and drains actual work; no current-owner
fallback. Caller loss before dispatch prevents it; possible dispatch preserves
uncertainty while work drains. An outer waiter ending releases no actual permit.
Ghost reads emit no presence/typing/read receipt. No contact/conversation/member/
message/reference/outbox/cache writes, event ingestion or synthetic service messages.
Internal readback issues no cursor/choice/pair proof and never calls preview.

## One raw attempt, honest RPC acknowledgement and genuine readback

Validate original raw answer params EXACT account_id/chat_id/user_id/approve,
literal boolean; reject all extras/nulls/aliases/coercions before SDK decoding can
discard them. No context/hash/link/date/force/dry_run hidden on the frozen wire.
Direct native callers ALSO need the live exact native pair proof. App independently
matches its one-use original proof, selected pair/context and immutable operation.
Repeat ALL fresh group/self/user/target/link and three exhaustive importer reads
before dispatch. Selected request date/about/source/hash/label/configuration drift,
missing request, new joined row, membership/authority/ownership loss or expiry
refuses BEFORE mutation. Compare every original preservation counterpart; do not
merge changed facts into the reviewed request.

Send exactly ONE raw HideChatJoinRequestRequest with original InputPeerChannel
and original InputUser. approve=true sets approved=True/bit0; decline sets
approved=None/bit0 ABSENT (never a serialized Bool field). request_retries=0,
connection_retries=0,auto_reconnect=false,flood_sleep_threshold=0. No hide-all,
ordinary invite/AddChatUser/InviteToChannel, import/export/edit link, ban/delete,
second mutation, rollback, repair, migration, replay, outbox or fallback.

Accept as RPC ACK ONLY an exact bounded pinned Updates/UpdatesCombined returned
by THAT invocation, with strict vectors/date/seq and ordered seq_start. Empty
updates/users/chats vectors are allowed: Telegram promises a method result, not
a target event. Bool/dict/truthiness/short/UpdatesTooLong/wrong/foreign/malformed
envelopes are insufficient. Validate every referenced auxiliary identity against
preserved facts; never ingest updates. Optional target participant evidence must
not contradict the chosen operation: for approve require at most one coherent
selected transition by self from absent/validated original Left to ordinary
ChannelParticipant, with exact original channel/user, valid date/qts,
via_chatlist=false and source invite absent or matching the retained link.
For decline, any target membership transition is outside this supported ACK
subset. Duplicate/foreign actor/contradictory target evidence is unknown. A bare
pending-count update is no independent success proof. No mandatory participant
event is fabricated for EITHER answer, especially decline.

After valid ACK ALWAYS perform genuinely new group/self/user/self-role, targeted
membership, aggregate pending, link-specific pending and joined-importer reads,
including new empty tails; no cached/ACK row or UI refresh substitutes. Apply the
same bounds/identity/authority/configuration/preservation rules and finish within
original ownership/expiry:

| Answer | Required fresh post-state |
| --- | --- |
| Approve | Selected absent from BOTH complete pending scans; exactly one NEW selected joined importer on the SAME link, requested=false,via_chatlist=false,approved_by=self,about absent, valid joined date; targeted exact ordinary ChannelParticipant(selected), valid date, rank/subscription absent. |
| Decline | Selected absent from BOTH complete pending scans AND complete same-link joined scan; targeted original supported nonmembership remains (Left versus genuine exact-request USER_NOT_PARTICIPANT may differ as two absence observations). |

Approval's joined date and participant date are new independent observations;
do not equate them to the old request date or each other. If an optional ACK new
participant was present it must equal the targeted new participant. Another
approved_by, ordinary membership without the new importer, a remaining/recreated
pending row, missing/partial/denied read, permission loss, banned/admin/subscribed
target, changed hash/link/configuration or ownership loss cannot confirm. A
disappeared row, lower count, service message, or already-state error alone is
NEVER success. Only ACK AND exact required post-state AND preservation/lifetime
checks emit native literal `{}`; App converts it to literal null.

This explicitly chooses an RPC-acknowledgement plus observed-post-state contract,
not ADR0064/0065's mandatory actor-transition ACK. Telegram publishes no unique
decline receipt or request-incarnation token. Decline success means “Telegram
acknowledged decline; the request is no longer pending and this person is not a
member.” It does not prove that no concurrent administrator/withdrawal contributed
to absence. Approval additionally observes approved_by=self; it still cannot
exclude another session of the same account. Same-second withdrawal/re-request
with identical visible fields cannot be detected. No server CAS/isolation,
complete race detection, sole causation or rollback is promised. If root requires
those stronger guarantees, this mutation slice is blocked by primary evidence;
do not invent events or silently weaken the requirement in implementation.

Trusted exact-mutation Telegram rights/private/identity/capacity denials,
HIDE_REQUESTER_MISSING and USER_ALREADY_PARTICIPANT are definite refusal consuming
proof, never acknowledged equality. Generic translated/local errors are not
trusted server denials. After possible dispatch, unsupported/lost/contradictory
ACK, timeout/cancel/disconnect, readback failure/drift or deadline/ownership loss
is outcome_unknown/retry_safe:false EVEN after a valid ACK. Later list/equality
cannot upgrade that receipt. No automatic retry, invite or fresh proof issuance.

## Exact App contract, immutable review and acceptance

```ts
type JoinRequestRow={userId:string;userLabel:string|null;
  requestedAt:string|null;about:string|null};
type GroupJoinRequestsPage={thread:Thread;requests:JoinRequestRow[];
  nextCursor:string|null;selectionContext:string|null};
readGroupJoinRequests({thread:Thread,limit:32,cursor:string|null})
  :Promise<GroupJoinRequestsPage>;
type GroupJoinRequestView={thread:Thread;userId:string;context:string|null;
  title:string|null;userLabel:string|null;kind:"supergroup"|null;
  state:"pending"|"already_member"|"unavailable";
  requestedAt:string|null;about:string|null;canApprove:boolean;canDecline:boolean};
checkGroupJoinRequest({thread:Thread,userId:string,selectionContext:string})
  :Promise<GroupJoinRequestView>;
answerGroupJoinRequest({thread:Thread,userId:string,context:string,approve:boolean})
  :Promise<null>;
```

All App fields required, exact closed objects, topicId=null; requestedAt is
validated RFC3339 or explicit null. No native DTO extras leak through projection.
selectionContext requires actual retained page capacity; only rows with safe
nonblank labels and concrete valid date can be checked. Fresh preview may observe
changed safe labels/date/about and display those in a NEW review; it must not
rewrite an open review. context exists iff BOTH can booleans=true and original
App/native evidence and capacity match. Required nulls remain explicit on both
transports. Answer literal null only, nonreplayable on BOTH transports;
missing/undefined/object/truthy/false/lost possible-dispatch results are unknown.
Preserve existing link/invite object decoders and null-only setters.

The Requests panel exposes explicit Refresh/Next, single row selection, then
Check/Проверить. The immutable named human review shows original account/group/
person labels, literal request date/bio and exactly “Approve join request” or
“Decline join request”. Approval explains group admission. Decline explains request
dismissal and that it does not ban the person or stop a future request. No raw
IDs/hashes/tokens/link URLs/raw payloads or implementation details in product flow.
Treat request bio as untrusted literal selectable text; no auto links, previews,
HTML, instruction execution or receipt copying of its contents.

Only explicit Approve/Decline confirmation submits the exact pair/context/
operation/review revision. Selection/page/refresh/account/group/topic/run/capability/
expiry changes revoke review; never replace the context under it. Preserve
selection/operation drafts separately through remount/A→B→A, requiring a fresh
Check/new review. Preserve all message/file/contact/invite/default-permission
drafts. New reads invalidate sibling authority and clear invite displays while
retaining drafts/receipts.

Extend the SAME CoreClient group ledger's combined64 safe receipts across EIGHT
families. Retain immutable attempt id/thread and captured account/group/person
labels, named approve/decline operation, safe intended meaning, phase
pending|acknowledged|refused|unknown and notice. No native IDs/tokens/hashes,
request bio, bearer links, contact/profile or raw ACK payload in receipt bodies/
logs/rendered text; opaque thread routing remains internal. Labels survive later
rename/navigation. Evict only acknowledged/refused, never pending/unknown; refuse
new work at uncertain capacity. Pending disables duplicate/account-affecting
mutations until actual settlement. Unknown survives refresh/remount/reconnect;
another deliberate attempt requires the existing separate-new-action
acknowledgement AND fresh list selection/Check/review. Refresh never resolves it.

Root reviewed this contract once and accepted the narrower invite-source scope,
API1.7 preview and honest decline acknowledgement limit. Implement/review the
protocol/null-preservation foundation before Native/App/UI.
No local runtime/tests/builds/dependency installs or real account/session/data/
VPN/power changes are authorized by this source-only task.

Focused acceptance sources must cover amended schema/SDK/registry/handshake and
required-null round trips, old/malformed API/method/cap refusal; raw exact boolean/
extra/date/ID/hash checks; whole-parent forum/private/unlinked gates; creator/
invite_users targeted self authority and received rights preservation; contact=false
requesters; every excluded peer/user/participant/source invite form. Prove real
last-date/InputUser paging, short-page continuation, empty-tail-only exhaustion,
cursor replay/expiry/foreign/nonprogress/traversal bounds, no auto selection/page/
dispatch, and immutable page-selection binding. Cover bounded aggregate-versus-
link request matching, absent-versus-empty bio, link replacement/revocation,
historical joined importer refusal, changing/recreated requests and genuine
selected absence.

Prove exactly ONE raw hide request and approved-bit presence/absence, complete
preflight comparisons, rich EMPTY ACK acceptance without invented target events,
bad/short/duplicate/conflicting ACKs, genuine fresh readback for BOTH operations,
new self-approved importer versus another admin/ordinary invite, no participant
event on decline, no disappearance/already-state success shortcut, read permission
loss and permanent unknown/nonretry. Cover no ingestion/cache/outbox/reinvite/
ban/link effects; eight-family64 proofs/receipts and all shared invalidators;
original admission60s; actual4-slot/lane/thread/storage retention after caller loss
and shutdown; original client/row/self/run replacement; both transports' null-only
answer; immutable selection/review/drafts/receipts through A→B→A/remount.

Use meaningful RU/EN desktop/375px behavior/focus/hit-area/geometry fixtures for
the changed Requests panel, long literal untrusted bio, named two-stage review,
refusal/unknown/receipt retention and no ID/link leakage. Inspect first new
captures once, then concrete changed failures only. One combined same-source
Actions Verify gate follows the accepted implementation batch; no count is
promoted here and no broader join-request management is claimed.
