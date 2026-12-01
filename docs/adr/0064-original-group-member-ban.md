# ADR0064: original-owned one-user group ban and unban

Accepted 2026-12-01 after one focused root contract review. This explicitly
accepts the additive API1.5 preview prerequisite below; implement and review the
protocol foundation before dependent builders. Source acceptance is not runtime
verification or real-account acceptance. Base
`dd9ab6a91749dabb68d80251d095ea827374e31b` is the verified API1.4/database-schema15
checkpoint (App100/native87, 121 core-to-plugin methods, Verify46708956278,
public df516a7). The owner resumed feature work. This document changes only the
contract; the protocol amendment is accepted but not implemented here, and no
runtime readiness is claimed.

Ban one explicitly selected ordinary member permanently, or remove one explicitly
selected pure permanent view ban, in an existing whole private unlinked ordinary
supergroup, including a forum parent. Retain frozen `members.ban`; an explicit
pure pair-preview addition is a prerequisite. Basic groups, finite bans, removal
without an enduring ban, invitations/rejoining, admins/creators/demotion, partial
individual restrictions, default permissions, batches and other peer forms are
outside this slice. No merged cross-platform thread is introduced.

## Frozen seam and primary evidence

`schemas/methods/groups.json` defines
`members.ban({account_id,chat_id,user_id,banned:boolean,until?:Timestamp|null}) → Empty`,
gated by `members.ban`. Timestamp is RFC3339, not Unix milliseconds or native TL
seconds. Empty is an open frozen DTO; this handler's confirmed result is the
literal `{}`. No mutation signature/result/capability meaning is amended.
ADR0029's `members.list` pages are observations only: role, count, filter, page
absence or a UI selection never grants mutation authority. Neither frozen
`chats.get` nor `contacts.info` addresses this group/user pair.

Pinned Telethon1.46.0/layer233 `api.tl:781–800,1306,2952`, generated
`telethon/tl/functions/channels.py:411–453,974–1007` and
`telethon/tl/types/__init__.py:6160–6214,6759ff,47219–47300` establish:

```text
channels.EditBannedRequest#96e6cd81(channel:InputChannel,
    participant:InputPeer,banned_rights:ChatBannedRights) → Updates
ChatBannedRights#9f120418(flags,until_date:int)
ChannelParticipantBanned#d5f0ad91(left?,peer:Peer,kicked_by:long,date:int,
    banned_rights:ChatBannedRights,rank?)
UpdateChannelParticipant#985d3abb(channel_id,date,actor_id,user_id,
    prev_participant?,new_participant?,invite?,qts,via_chatlist?)
```

[Official rights](https://core.telegram.org/api/rights#banned-rights) distinguish
individual bans/restrictions from admin and default rights; basic-group removal
uses a different method. [EditBanned](https://core.telegram.org/method/channels.editBanned)
returns Updates and documents rights/identity/private-peer denials. It promises
neither a particular rich acknowledgement nor server CAS.
[ChatBannedRights](https://core.telegram.org/constructor/chatBannedRights) uses
inverse prohibitions; view_messages prohibits viewing, and duration outside the
30-second/366-day window is treated as forever. Pinned
`telethon/client/chats.py:974–1122` explicitly documents view_messages alone as a
ban and date0 as permanent. Its `kick_participant` implementation at1124–1194
first sends exactly view_messages with no expiry, then sends empty rights: that
two-mutation removal helper is forbidden here. This source proves the individual
view-ban meaning; its generic edit_permissions builder is not adopted.

Pinned Desktop commit `c263e5aaf90b30ae928c9d053296b569165cdc75`
[canBanMembers/canRestrictParticipant](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L717)
requires creator/BanUsers and excludes self.
[Unblock](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_chat_participants.cpp#L795)
sends mask0/date0, without inviting. Its
[kick rights](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L495)
also set numerous sending bans and use INT32_MAX. Those are different supported
client choices, not evidence that extra bits/date normalization can be erased
here. This slice deliberately refuses that form for unban.

[GetParticipant](https://core.telegram.org/method/channels.getParticipant) is the
genuine targeted read. [Banned](https://core.telegram.org/constructor/channelParticipantBanned)
contains independent left/rights/date/kicker fields; class name or left alone
cannot distinguish a view ban from restricted membership.
[UpdateChannelParticipant](https://core.telegram.org/constructor/updateChannelParticipant)
describes the affected user, actor and previous/new states.
[Left](https://core.telegram.org/constructor/channelParticipantLeft) means a user
left, not that they were invited back. Participant date and update-event date are
separate observations; do not assume they are equal.

Exact primary copies, SHA256 checks and original release/URL provenance are in
the private group-member-ban batch `primary/provenance.json`: pinned TL/generated
requests/types, Telethon client source, Desktop authority/participants and official
method/rights/participant pages. Pinned layer233 constructors take precedence
over the fetched live documentation layer. Publish no private source paths,
account data, captures or credentials.

## Exact supported state and permanent meaning

The only new ban request contains ChatBannedRights serialized with mask1/date0:
view_messages=true and EVERY other pinned ban false. The only unban request is
mask0/date0, admitted only from a fresh exact pure mask1/date0 ban. There is no
rights-merging heuristic, reset of a restricted member or assumption that hidden
rights are all allowed. An ordinary `ChannelParticipant` has no individual-rights
field; other participant constructors cannot be coerced into that original state.

Ban requires an exact ordinary ChannelParticipant for the chosen positive user
ID, valid native date, no rank and no subscription_until_date. Unban requires an
exact ChannelParticipantBanned with PeerUser(chosen), left=true, valid positive
kicked_by, valid date, no rank, strict decoded booleans and received mask1/date0.
Any extra ban bit, view_messages=false, missing/unknown wire evidence, date other
than0, malformed/foreign/non-user peer, partial/restricted/member-left/admin/self/
creator or unsupported participant form yields no action proof. Rank/subscription
forms are refused rather than silently discarded. Already banned for a ban, or
already unbanned/absent for an unban, is refusal, never success by equality.
Participant/event dates must be aware UTC datetimes with exact whole seconds in
0..INT32_MAX; qts/seq fields are strict nonnegative int32, never boolean/coerced.

Permanent means no scheduled expiry; an admin can explicitly unban later. This
release accepts `until` absent or explicit null ONLY, for either boolean. App
always omits it. Reject every supplied timestamp, including epoch, finite,
past/near-future/far-future values; do not convert them to0 or use a server-clock
threshold heuristic. Known finite restrictions and nonzero forever encodings are
unavailable, not labeled permanent. There is no finite-duration picker, local
expiry timer, automatic unban, follow-up removal, invitation or reinvitation.
Native wire date0 is constructed explicitly as the aware Unix epoch; null is
only the frozen caller convention for no expiry, not a received date observation.

All unedited rights remain original: group defaults, current-self restrictions,
admin privileges, other members and settings. The recognized rights mask remains
bits0..8,10,15,17..28, including manage_linked_peers. Reuse production
`permissions_wire.py` evidence for each received rights object: pinned decoder
identity, exact received-object provenance, raw mask/date and strict byte equality.
Ordinary constructed TL objects or reserialization alone cannot establish absent
unknown wire bits. Check target original/preflight, ACK previous/new rights and
readback, and all preserved group/default rights when present. Unknown or missing
evidence blocks writes; no broad decoder redesign, opaque flag forwarding or raw
payload capture is added. A server-normalized multi-flag/date response is unknown
after dispatch, never silently accepted or repaired. This conservative subset may
refuse legitimate existing bans and may report unknown for a real applied ban.

## Explicit additive pure preview prerequisite

Add exactly ONE core-to-plugin read, `members.preview_ban`, under new boolean
`members.ban.preview`, additionally requiring BOTH `members` and `members.ban`,
timeout60s. Never append user_id to chats.get, group input to contacts.info,
ID/dry-run semantics to members.list, or probing/no-op mutations to members.ban.
This must be an explicit reviewed API1.5.0 amendment, implemented coherently in
schema/registry/maintained SDKs, host, native and App. Database schema remains15;
registry becomes122 core-to-plugin methods plus the same two host services.
Existing signatures and major1 compatibility remain unchanged. Candidate App102/
native89 counts (two new App operations, preview plus formerly unimplemented ban
native handlers) are source targets, not verified support.

```text
params EXACT {account_id,chat_id,user_id}
result EXACT {chat_id,user_id,title,user_label,kind,state,can_set}
title,user_label: string|null
kind: "supergroup"|null
state: "member"|"permanently_banned"|"unavailable"
can_set: boolean
```

All fields required, additionalProperties=false on the new params/result only.
Use the existing narrow x-wire-preserve-null annotations for required nullable
result fields without changing old DTO policies. An observed member or pure
permanent ban can be read-only when authority/capacity is absent; state alone is
never authority. can_set=true requires concrete safe nonblank fresh labels/kind,
one supported original state, complete native evidence and actual proof capacity.
Otherwise can_set=false, no actionable proof. Bad/foreign/malformed reads are
errors, not synthetic unavailable success. Unavailable does not project an expiry
or pretend to establish that no ban exists.

Require actual InitializeParams.api_version major1/minor>=5, actual negotiated
preview/mutation methods and exact boolean capabilities in native/App/UI, with
connected enabled nonreconnecting original running account/plugin. Advertise
members.ban and members.ban.preview only on such an initialized run. API1.4 peers keep existing
features; this editor stays unavailable without a fallback. Frozen members.ban
direct callers ALSO require a live native pair proof; omission of an App token
from the wire is not a bypass. No extension token or caller hash is added to that
frozen mutation.

## Fresh original pair, authority and preserved counterparts

Use the existing bounded exact Full validation: same-account persisted whole
group row, topicId=null, exact InputPeerChannel/marked ID/positive channel ID and
nonzero signed64 access hash, messages.ChatFull with matching ChannelFull and
exactly one corresponding complete Channel. Require megagroup=true,broadcast=false,
private (no public/active username), has_link=false and complete linked_chat_id
absent. Forum parent is allowed; never follow a topic parent, migration or linked
peer. Reject basic/DM/self/user/bot, forbidden/empty/min/left, broadcast/gigagroup/
monoforum/community and unsupported or contradictory classification. Do not read
basic-Chat-only deactivated on Channel. Require join_request=false and no positive
Full requests_pending; this feature never reads/manages/approves join requests.
No absence-of-pending claim is inferred from omitted counts or recent_requesters.

Inside ONE shared guarded job freshly read full get_me(), exact group Full,
users.GetFullUser for the selected user, and targeted channels.GetParticipant for
BOTH self and target. Fresh self is complete nonmin/nondeleted User, self=true,
exact authenticated host ID and original nonzero signed64 hash; never cached
input_peer=True self. Require coherent self creator role in Channel and exact
ChannelParticipantCreator, OR coherent current-self ChannelParticipantAdmin and
ChatAdminRights.ban_users=true. Validate/compare all self admin fields, self role,
dates and IDs. Channel's current-self banned_rights must be absent. Membership,
default rights, another admin bit, list role, counts, boosts or can_edit on another
admin confer no authority. Server authorization remains final.

Re-resolve exact selected InputPeerUser, full nonmin/nondeleted ordinary User,
nonbot/nonself, positive ID and nonzero signed64 hash; require exact UserFull.id
and unique coherent full User in auxiliary rows. No contact requirement is added:
selection comes from the group's observed member list. Capture/compare actual
contact/blocked/name/username/flags without changing contacts or treating contact
status as authority. No UserEmpty, hash-only identity, peer-channel-as-user,
arbitrary ID entry or ID-as-name fallback. Require fresh safe nonblank user label.
Every targeted response must be exact channels.ChannelParticipant with strict
bounded unique auxiliary identities, correct pair and supported state. Genuine
USER_NOT_PARTICIPANT is unavailable before dispatch, never an unban proof.

Capture original storage observation and actual conversation row id/created_at/
kind; original account/client/plugin/work/run/handshake/API/schema/capability
identity AND immutable values/methods; native self ID/hash, exact group/user input
constructors/IDs/hashes, labels, full classification/title/about, current-self
role/admin/restrictions, target role/left/rank/subscription/date/kicker/raw rights,
default-rights original presence/mask/date/all fields and existing known slow/TTL/
notification settings, coordination epoch and original admission time. Rights
defaults need not match the permission editor's sending/date subset: they are
preserved observations here, never normalized or edited. Missing evidence needed
for a preservation comparison grants no proof. Bound text≤32KiB each, each Full/
targeted/user/ACK envelope≤1MiB, chats/users≤256 each, updates≤512 and App preview
≤128KiB. No pagination/fanout, unbounded logs or partial proof after oversize data.

## Shared lanes, one-use evidence and actual settlement

Reuse the SAME settings Service:4 actual App slots, nonwaiting account lane,
whole-thread lock and original storage binding; SAME native4/plugin pool/account
sync_lock and lifecycle drain. Add this sixth GROUP proof family to the existing
combined≤64 registry; invitation choice contexts also count there. Do not create
a second pool/ledger or merge the independent chat-flag proof budget. No live
proof eviction; at capacity return known safe read-only observations without a
proof or refuse admission, never discard uncertain work.

Every admitted chats.get path, chats.set_flags, chats.set_auto_delete,
group.edit_title/about, group.set_slow_mode, group.invite_link,
group.set_permissions, contacts.list, members.preview_invite/members.invite and
members.preview_ban/members.ban invalidates ALL account metadata/slow/link/default-
permissions/member-invite/member-ban authority BEFORE replacement, even on failed
reads. Preserve existing invitation choices' invalidation. At ban/unban admission
consume the exact pair proof and invalidate siblings. Native retains detached
evidence only for that selected pair/state/operation. Extend UI chatSettingsWork,
capability fingerprints, close/revoke/cleanup and count paths coherently. Existing
members.list stays in its observation read pool and cannot issue/renew authority;
explicit list refresh/filter/selection changes clear this UI review. Folder work
may contend on the existing native sync_lock within deadline without authority.

TTL60s starts at ORIGINAL pair-preview admission, before metadata/network work.
No issuance-at-completion clock, implicit setter preview or deadline renewal.
Mutation deadline includes lock wait, preflight, one dispatch and confirmation,
clamped to that expiry. Missing/expired/wrong-pair/wrong-operation proof refuses
without a network mutation. Hold actual slot/lane/thread/storage binding until
real settlement after caller cancellation/timeout/disconnect. Check original
ownership around every await/adoption and owned DB operation; no replacement row,
current-owner/client/self/capability adoption. Stop/reconnect/remove/recreate/self/
caps/version/storage loss revokes authority and drains actual work. Caller loss
before dispatch prevents it; after possible dispatch preserves uncertainty during
drain. An outer waiter ending never releases an unsettled actual permit.

Preserve existing Ghost behavior; pure preview emits no presence/read receipt or
typing. No contact/member/conversation/message/reference/outbox/cache update,
synthesized service message, event ingestion or
invite-link disclosure. Keep ADR0060 redaction on all Full consumers. Internal
readback issues no proof and never calls the issuance preview method.

## One native attempt, rich target transition and genuine readback

Validate original RAW inbound params before generated SDK models discard extras.
Accept ONLY exact required account_id/chat_id/user_id/banned plus optional until
absent or literal null. IDs must match the original proof and platform-canonical
positive target ID; banned must be a literal boolean matching the reviewed
transition. Reject numeric/coerced IDs/booleans, aliases, lists and ALL extra
params (rights, user_ids, topic, rank, dry_run, history, revoke, context, hashes).
New preview has only its three fields.

Immediately preflight the same fresh self/group/user/self-participant/target reads
and compare all original counterparts, including target constructor/role/date/
kicker/left/rights and human labels. Target changing role or already matching the
requested state refuses BEFORE mutation; do not demote, silently retarget or call
it successful. Validate counters/sequence fields without treating unrelated member
counts, read/online/usage counts as equality predicates. Never merge drift into
the old review. Send exactly ONE raw channels.EditBannedRequest with original
InputChannel and InputPeerUser and the explicit mask/date specified above.
Keep request_retries=0,connection_retries=0,auto_reconnect=false,
flood_sleep_threshold=0. No generic edit_permissions/kick helper, DeleteChatUser,
admin edit, default edit, second mutation, delayed unban, retry/replay/outbox,
compensation, link/contact/message/migration fallback or reinvitation.

Success ACK requires exact pinned rich Updates/UpdatesCombined, strict bounded
vectors/date/seq and ordered seq_start, with EXACTLY ONE matching
UpdateChannelParticipant: original channel/user IDs, actor_id=self, valid date
and qts, via_chatlist=false, invite absent, previous participant exactly the
preflight original and new participant as follows:

| Reviewed operation | Required new target state in ACK |
| --- | --- |
| Permanent ban | exact ChannelParticipantBanned, PeerUser(target), left=true, kicked_by=self, valid participant date, rank absent, lossless mask1/date0 |
| Unban | exact ChannelParticipantLeft(PeerUser(target)), no rights or member/admin role |

Previous banned rights also need fresh receive provenance. Do not require
participant date to equal event date or assert what the server's date measures.
Unsupported absent previous/new states are insufficient in this slice. Validate
unique matching full group/user/self auxiliary rows against original identities,
hashes, labels/classification/defaults; auxiliary rows alone never confirm.
Reject duplicate/conflicting target transitions, promotion/demotion/restriction/
join evidence, foreign actor/peer, malformed/contradictory target rights and
unexpected target setting changes. If a target removal service message is also
present during ban, it must be a coherent exact target MessageActionChatDeleteUser
for the chosen user and self actor; it cannot replace the participant witness.
Do not treat unrelated well-formed updates as authority or ingest raw ACK updates.

Bare UpdateChannel, counts, service removal alone, empty/foreign rich Updates,
short/unsupported envelopes, UpdatesTooLong, Bool, dictionaries, truthiness and
NOT_MODIFIED cannot acknowledge the operation. This intentionally narrow ACK
subset can yield unknown for a genuine server change; no later equality repairs
an insufficient acknowledgement.

After valid ACK ALWAYS perform genuine new targeted GetParticipant plus fresh
self/group/user/self-role preservation reads. Ban requires the exact ACK banned
state, including date/kicker/left/rank and fresh mask1/date0 evidence. Unban requires
exact target ChannelParticipantLeft OR genuine USER_NOT_PARTICIPANT from that
exact targeted request, while the independent fresh user/group reads still prove
the original pair and preserved counterparts. Restricted/banned/ordinary member/
admin/creator readback cannot confirm this unban: joining is not its promised
result. ACK-only rows, cache, a page/filter absence, requested values or count
deltas cannot substitute. No new proof/list refresh is returned. Emit literal
native `{}` only after both ACK and readback and original lifetime checks.

Trusted exact-mutation Telegram rights/identity/private/deleted/invalid-ban denials
are definite refusal consuming the proof. A genuine not-modified/already-state
denial is also refusal, never success. Generic translated/local errors are not
trusted Telegram denials. After possible dispatch, malformed/lost/unsupported or
contradictory ACK, timeout/cancel/disconnect, original lifetime/storage/identity
loss, normalization, failed/mismatched readback or deadline exhaustion is
outcome_unknown/retry_safe:false, even after valid ACK. No automatic retry/unban/
reinvite/rollback; later membership observations cannot relabel that receipt.

There is no server CAS, isolation, attribution of every concurrent change or
rollback. Another admin can promote/restrict/ban/unban/reinvite between preflight,
write and readback; preflight/readback detect some races, not every overwrite.
The handler requests only the reviewed target's exact view-ban transition and
never requests other-right/default/admin/settings changes. Concurrent unexpected
effects are not repaired by silently overwriting new state.

## App boundary, explicit human review and safe receipts

```ts
type GroupMemberBanView={thread:Thread;userId:string;context:string|null;
  title:string|null;userLabel:string|null;kind:"supergroup"|null;
  state:"member"|"permanently_banned"|"unavailable";canSet:boolean};
readGroupMemberBan({thread:Thread,userId:string}):Promise<GroupMemberBanView>;
setGroupMemberBan({thread:Thread,context:string,userId:string,banned:boolean}):Promise<null>;
```

All request/result fields required, topicId=null. Strict App decode checks exact
pair and nullable field presence; issue one opaque App context only for complete
matching native evidence, original scope/lifetime/capacity and can_set=true.
Otherwise context=null,canSet=false with known safe observations retained. Context
binds target and state: member permits banned=true only; permanently_banned permits
false only. Both native and App retain their own guarded one-use evidence. Native
returns literal empty object; App returns literal null. Both transports require
literal null and nonreplayable mutation behavior; missing/undefined/object/truthy/
false/lost possible-dispatch results are unknown. Preserve invitation/link object
decoders and all existing null-only setter validation.

Extend the existing Members panel with ONE explicit selected row and “Check /
Проверить” action, from ordinary-member rows in All or rows in Banned. No automatic
first-row selection, multi-select, ID entry, cross-platform identity/person merge, role-based
optimistic write, profile/thread navigation side effect or invitation shortcut.
The list merely selects whom to check; current native pair state determines the
available operation. Unknown/deleted/unnamed/unsupported rows remain unavailable.
Use literal fresh labels, optional observed username for ambiguity, no raw IDs,
hashes/tokens/phone or implementation details in the flow.

Separate immutable review shows fresh group/person labels, selected account label
and exactly “Ban permanently / Заблокировать бессрочно” or “Unban /
Разблокировать”. Explain that permanent ban removes access with no scheduled
expiry; unban removes the ban and does not add the person back. Show unsupported
duration/restriction forms as unavailable without inferring an expiry. Explicit
confirmation submits that exact pair/context/boolean. Capture thread/account,
selected internal ID, original context/revision, fresh labels and operation;
selection/filter/group/account/topic/refresh/expiry/capability/run changes invalidate
review. Never replace labels/context under an open review or infer success from a
refreshed list. Retain selection drafts separately across remount/A→B→A, but
require a new Check/review before stale selection can submit. Preserve all message,
file, contact, invitation and default-permission drafts. RU/EN desktop/375px and
keyboard/focus/hit areas remain required; bubbles stay left-aligned and accent
selection recolors accents only.

Extend the SAME CoreClient group ledger: combined≤64 safe receipts across SIX
group families. Retain immutable attempt id/thread/account label/group label/user
label/operation/permanent meaning, phase(pending|acknowledged|refused|unknown) and
safe notice; no native user IDs/tokens/hashes/ACK/contact/profile data in receipt
payloads, logs or rendered text. Internal routing stays opaque. Captured labels
survive renames/navigation. Evict only acknowledged/refused, never pending/unknown;
refuse new work at uncertain capacity. Pending disables account-affecting mutation
controls and duplicate submit while actual work settles. Unknown survives refresh/
remount/reconnect; another deliberate attempt needs the existing separate-new-
action acknowledgement plus fresh Check/review. Refresh invalidates sibling
authority and clears invite-link displays while retaining receipts/drafts.

## Focused acceptance after contract review

Root performs one focused contract review before builders. Only after acceptance,
implement/review the API1.5 preview foundation once before dependent native/App/UI
work. Do not activate through API1.4, hidden getter params or mutation probes if
the amendment is not accepted. This contract runs no local app runtime/tests/
builds/dependency installs and accesses no real messages, sessions or accounts.

Focused source/fixtures must cover exact raw/schema/SDK required-null negotiation,
old/malformed API/capability refusal without fallback; original selected pair and
fresh self/group/user IDs AND hashes, self admin/creator and target ordinary/pure
ban state; every excluded peer/topic/public/link/rank/subscription/finite/partial/
unknown flag/date case; literal bool/extra/timestamp rejection; native direct-call
proof requirement and original read-admission60s deadline. Use genuine received
raw-rights negative fixtures and the production decoder path, not constructed
objects alone. No live tests on real accounts.

Prove one raw request and exact masks/dates, preservation of every unrelated
right/default/admin/setting/contact/label/hash, no equality/not-modified success,
strict actor/previous/new rich ACK with contradictory/foreign/duplicate/missing/
short/normalized cases, new targeted readback for BOTH operations and genuine
USER_NOT_PARTICIPANT handling only in the specified place. Cover definite refusal
versus permanent unknown/nonretry, no automatic unban/reinvite/cache/event/outbox
effects, combined SIX-family64 proofs/receipts, every shared invalidator, actual
4-slot/account-lane/thread/storage retention after caller loss and stop drain,
original client/row/self/run replacement, both transports' null-only result,
immutable review/selection/receipt retention and account/topic A→B→A. Inspect changed
RU/EN desktop/375px/focus once; one combined same-source cloud Verify gate follows
the reviewed implementation batch. This slice claims no broader member management.
