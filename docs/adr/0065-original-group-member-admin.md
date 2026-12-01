# ADR0065: original-owned one-user group administrator changes

Accepted 2026-12-01 after one focused root contract review. This explicitly
accepts the additive API1.6 preview and lossless received-admin-mask prerequisites;
implement and review both foundations before dependent feature builders. Base `6536d73863660bd3afc60550880d657070f5665c` is the verified
App102/native89, API1.5/database-schema15 checkpoint:122 core-to-plugin methods,
Verify46730722125, public6dbf972. Feature work was explicitly resumed. This is a
source-only contract, with no implementation, support-count increase or runtime
readiness claim.

Promote one explicitly selected ordinary member, edit a supported administrator's
named privileges, or demote a supported administrator in an existing whole
private unlinked ordinary supergroup, including a forum parent. Keep frozen
`members.set_admin` unchanged. An explicit pure pair preview and lossless received
admin-rights evidence are prerequisites. No basic groups, ownership transfer,
self/creator edits, rank editor, anonymous/story/linked-peer/welcome-message
management, restrictions/bans, resetting defaults, invitations, batches,
migration or broader peer forms are included.

## Frozen seam and primary evidence

`schemas/methods/groups.json` and plugin-api §11.18 freeze
`members.set_admin({account_id,chat_id,user_id,admin:boolean,rank?:string|null,
rights?:map<string,boolean>|null}) → Empty`, gated by boolean `members.admin`.
Keep its signature, result and60s timeout. The supported handler subset below
rejects unsupported optional forms without changing this schema. Confirmed native
success is literal `{}`. ADR0029 member pages select a person; their role, rank,
count, filter and page absence confer no authority. Existing chats.get,
contacts.info and the ban/invite previews do not supply this admin pair proof.

Pinned Telethon1.46.0/layer233 TL and generated source establish:

```text
channels.EditAdminRequest#9a98ad68(channel:InputChannel,user_id:InputUser,
    admin_rights:ChatAdminRights,rank:flags.0?string) → Updates
ChatAdminRights#5fb224d5(flags)
ChannelParticipant#1bd54456(flags,user_id,date,subscription_until_date?,rank?)
ChannelParticipantCreator#2fe601d3(flags,user_id,admin_rights,rank?)
ChannelParticipantAdmin#34c3bb53(flags,can_edit?,self?,user_id,inviter_id?,
    promoted_by,date,admin_rights,rank?)
UpdateChannelParticipant#985d3abb(channel_id,date,actor_id,user_id,
    prev_participant?,new_participant?,invite?,qts,via_chatlist?)
```

[Official EditAdmin](https://core.telegram.org/method/channels.editAdmin) says an
omitted rank leaves it unchanged and documents rights, rank, fresh-admin,
creator, identity and private-peer refusals. It promises neither a particular rich
Updates witness nor CAS. [Official rights](https://core.telegram.org/api/rights#admin-rights)
distinguish this granular supergroup method from basic-group EditChatAdmin.
[ChatAdminRights](https://core.telegram.org/constructor/chatAdminRights) defines
positive privileges, including add_admins limited to equal or narrower rights,
and the inherent admin access represented by other. No administrator mask is a
default-member permissions map.

Pinned Desktop commit `c263e5aaf90b30ae928c9d053296b569165cdc75`
[canEditAdmin](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L849)
excludes self and otherwise uses creator or AddAdmins plus target editability.
Its [editor](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/peers/edit_participant_box.cpp#L535)
limits delegated rights and its [save/dismiss paths](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/peers/edit_participant_box.cpp#L724)
distinguish nonzero admin rights from empty demotion rights, adding Other on save.
This contract makes base admin access explicit instead of silently adopting its
mask filtering, defaults, dependency fixes, bot handling or ownership flow.
[Targeted GetParticipant](https://core.telegram.org/method/channels.getParticipant)
supplies the actual pair state. The [admin participant](https://core.telegram.org/constructor/channelParticipantAdmin)
has separate editability, self, promoter, date and rank observations;
[the transition update](https://core.telegram.org/constructor/updateChannelParticipant)
has an actor and previous/new states. Never infer one field from another.

Pinned `telethon/client/chats.py:825–972` is specifically unsuitable: edit_admin
builds a fresh limited rights object, substitutes is_admin for omitted flags,
normalizes megagroup post/edit rights and passes `title or ''`. Use the raw pinned
request, never that helper or a guessed generic client method. Layer233 adds
manage_linked_peers and manage_welcome_messages absent from the fetched live
constructor page; pinned generated source wins. Exact primary copies, source
URLs, version provenance and SHA256 hashes are in the private admin batch
`primary/provenance.json`. Publish no private source paths or account data.

## Bounded rights profile and exact rank semantics

The editor has these EIGHT fixed named switches; it is not an arbitrary map UI.
true grants and false removes exactly the corresponding positive admin bit.

| Key | Bit | Human meaning |
| --- | --- | --- |
| change_info | 0 | Change group information |
| delete_messages | 3 | Delete other people's messages |
| ban_users | 4 | Ban/restrict members |
| invite_users | 5 | Invite members |
| pin_messages | 7 | Pin messages |
| add_admins | 9 | Appoint administrators with equal or narrower privileges |
| manage_call | 11 | Create and administer group video chats |
| manage_topics | 13 | Create, delete and modify forum topics |

All administrators in this supported profile additionally have explicit
`other=true`(bit12). The review explains base administrator access: admin log,
member lists, statistics where available, seeing anonymous administrators and
bypassing slow mode. Promotion may select no optional switches and still grant
this access. This is a reviewed fixed role grant, not automatic inference from
an empty rights map. manage_topics can be true only for the exact forum parent;
it must be false in an ordinary nonforum supergroup. It never grants topic-scoped
administration or makes a topic a mutation target.

Pinned recognized admin bits are exactly0..5,7,9..20. In this first slice the
target's other known bits MUST all be false: post_messages, edit_messages,
anonymous, post_stories, edit_stories, delete_stories, manage_direct_messages,
manage_ranks, manage_linked_peers and manage_welcome_messages. A target with any
such bit true, other=false, or unknown received bits gets no write proof, even
for demotion. Do not silently drop unsupported privileges, manufacture meanings
for new flags, or expose a destructive reset to make the profile fit. Current
self may hold additional known bits; preserve and compare every one of them.

| Fresh original state | Frozen setter subset | Exact outgoing rights |
| --- | --- | --- |
| Ordinary member, no rank/subscription | admin=true; rights contains exactly all eight switches AND other:true | Those explicit nine values; every other pinned flag=false |
| Supported editable admin | admin=true; nonempty patch of1..8 named switches; other absent | Detached original whole object, changing only submitted bits |
| Supported editable admin with rank ABSENT | admin=false; rights absent | All pinned admin flags=false, mask0 |

Reject missing/null/empty promotion rights; missing/null/empty edit patches;
other in an edit patch; null or any supplied rights for demotion; unknown keys,
aliases, numbers, strings, truthiness and extra request properties. A supplied
`rank` property, INCLUDING null or empty text, is unsupported for every operation.
App always omits rank. Set native request rank=None so wire rank flag0 is absent;
never forward an empty string or helper default. Existing admin rank is observed
and preserved literally, including absent versus present-empty. Safe bounded
nonempty ranks are also editable without changing them. Demotion is unavailable
for ANY present rank, including empty: there is no promise that changing role
preserves a tag. Ordinary members with a rank/subscription form are unavailable.
This does not declare those legitimate Telegram forms invalid.

An edit whose submitted values all match is refused before dispatch, as is a
role-incompatible transition. This is not acknowledged equality. Clearing all
eight optional switches retains other=true and remains an administrator; only
the separately reviewed Demote operation sends mask0. No automatic demotion,
base-bit insertion/removal during edits or rank normalization occurs.

### Received admin masks are an explicit implementation prerequisite

Pinned ChatAdminRights.from_reader consumes flags and discards unknown bits;
_bytes reconstructs known flags. Exact class/to_dict/reserialization/negotiated
layer alone cannot prove losslessness. Existing production permissions_wire.py
only witnesses ChatBannedRights, not ChatAdminRights. Extend its bounded pinned
receive-path approach to this exact constructor before enabling this feature:
actual received32-bit mask, decoder/version identity, exact decoded-object
provenance and strict byte equality. Validate all19 decoded flags as literal
booleans and reject bits outside the pinned mask, shape mismatch, later object
mutation, missing evidence or incompatible decoder integration. Apply this to
group/self/target rights, preflight, ACK previous/new and readback. Reuse existing
banned mask/date provenance for unchanged default/restriction objects.

Keep evidence scalar and attached to its received object; no raw capture/logs,
unbounded cache, caller-context assumption across the separate receive task or
temporary process-global hook swaps around requests. Any decoder installation
is one-time, pinned and transparent to unrelated reads. A genuine raw unknown-bit
fixture through the production decoder is required; constructed TL objects do not
prove this guarantee. Without it, reads remain read-only and no proof is issued.
Unknown flags are refused, never forwarded opaquely or silently cleared.

## Explicit additive pair-preview prerequisite

Add exactly ONE pure core-to-plugin read `members.preview_admin`, capability
`members.admin.preview`(boolean), additionally requiring BOTH `members` and
`members.admin`, timeout60s. This requires an explicitly accepted API1.6.0
amendment, coherently implemented/reviewed in schema, registry, maintained SDKs,
host, native and App BEFORE activation. Database schema remains15; the additive
registry would contain123 core-to-plugin methods plus the same two host services.
Existing mutation and DTO signatures remain unchanged. No candidate handler or
App counts are promoted here.

```text
AdminRights = EXACT object containing the eight table keys, ALL required booleans
params EXACT {account_id,chat_id,user_id}
result EXACT {chat_id,user_id,title,user_label,kind,state,rights,grantable,rank,
              can_set,can_demote}
title,user_label,rank: string|null
kind: "supergroup"|null
state: "member"|"admin"|"unavailable"
rights,grantable: AdminRights|null
can_set,can_demote: boolean
```

All fields required; additionalProperties=false on these new objects. Use narrow
x-wire-preserve-null annotations for every required nullable result field,
including nested known-type/typed wrapper round trips; do not change old DTO null
policies. rights is the observed supported admin profile's eight values or null;
member rights=null. grantable is the eight-key allowed grant ceiling or null,
never a request/default map. can_set=true means supported original member permits
promotion or supported original admin permits edit, with complete original proof,
safe nonblank fresh labels/kind, grantable values and real capacity. Base access
requires creator authority or a literal self other=true bit; a noncreator lacking
it receives no actionable proof. Base access is implicit only in this explicitly
declared profile. can_demote=true additionally
requires supported admin and absent rank. can_demote implies can_set.

Known role/labels/rank may remain read-only; unsafe/unsupported profile rights are
null, can_set=false,can_demote=false, with no proof. Do not project unsupported
admin privileges as eight false switches. Bad/foreign/malformed reads are errors,
not synthetic unavailable success. null rank means genuinely absent when the
supported admin profile is actionable; it must never be guessed from missing data.
With no authority/capacity, grantable=null and no action proof.

Require actual InitializeParams.api_version major1/minor>=6, actual registered
and negotiated preview/setter methods, all three exact boolean capabilities and
an enabled connected nonreconnecting original running account/plugin in every
native/App/UI gate. Advertise the two admin capabilities only on such a run;
API1.5 peers retain their existing features. No hidden params on chats.get,
contacts.info or members.list; no reuse of ban/invite proofs, dry-run/equality
mutation probe or fallback. Direct frozen setter callers ALSO require live native
pair evidence; no caller hash/token is appended to its frozen wire signature.

## Fresh group, self and target authority

Reuse ADR0064's bounded whole-group predicate and exact Full validation: persisted
same-account row, topicId=null, original marked ID, positive channel ID and nonzero
signed64 hash, exact InputPeerChannel/InputChannel, matching messages.ChatFull /
ChannelFull and exactly one complete target Channel. Require megagroup=true,
broadcast=false, private(no public/active username), has_link=false and complete
linked_chat_id absent; forum parent allowed. Refuse basic/DM/self/user/bot,
forbidden/empty/min/left, broadcast/giga/mono/community, unsupported/contradictory
classification, migration, topic/link following, join_request=true or positive
Full requests_pending. Do not read basic-Chat-only deactivated on Channel, or infer
no pending requests from omitted counters. This feature manages no join requests.

Within ONE shared guarded job freshly read full get_me(), exact group Full,
users.GetFullUser for the selected user, and targeted channels.GetParticipant for
BOTH self and target. Self must be complete nonmin/nondeleted User,self=true,
exact authenticated host ID AND original nonzero signed64 hash, not cached
input_peer=True. Require either coherent Channel.creator=true and exact self
ChannelParticipantCreator, or Channel.creator=false and exact self
ChannelParticipantAdmin,self=true with admin_rights.add_admins=true. In the latter
case Channel.admin_rights must match the complete targeted self rights; for creator
it is absent or exactly matching. Channel.banned_rights must be absent. Preserve
all self rights, rank, editability, inviter/promoter and date facts where present.

Target is one complete ordinary nonbot/nonself/nondeleted/nonmin User with positive
selected ID AND original nonzero signed64 hash, exact InputPeerUser/InputUser,
matching UserFull.id and unique coherent auxiliary User. No UserEmpty, hash-only
identity, channel-as-user, contact requirement, ID entry or ID-as-name fallback.
Require safe nonblank fresh human label; capture exact first/last/name/username,
contact/mutual-contact/blocked and classification flags without changing contacts
or treating these observations as authority.

Promotion requires exact ChannelParticipant(selected), valid date, absent rank
and subscription_until_date. Editing/demotion requires exact
ChannelParticipantAdmin(selected),self=false,inviter_id absent,can_edit=true,
positive promoted_by, valid date, supported whole admin profile and validated
literal nullable rank. Require target can_edit=true EVEN for a creator actor;
this intentionally narrower gate refuses an uneditable target instead of relying
on owner override. Never edit/demote self, any ChannelParticipantCreator, an admin
without editability, banned/restricted/left/self/unsupported target, or promote an
already-admin target by pretending it is an ordinary member. Genuine targeted
USER_NOT_PARTICIPANT is unavailable before dispatch, never promotion authority.

For a noncreator actor BOTH original and requested target masks must be subsets
of the entire fresh self mask, including other and add_admins; no default-member
right substitutes for a missing self bit. This deliberately refuses editing even
to reduce a target whose original rights exceed the actor's. Creator bypasses
that subset check, not the target/profile/scope gates. grantable uses the actor's
literal eight bits(or all true for creator), with manage_topics=false outside a
forum. No bitwise AND/filter/normalization to make a forbidden request fit;
requesting any ungrantable true value refuses. Server authorization remains final,
including fresh-admin waiting restrictions; never guess a local waiting timer.

Dates are exact aware UTC datetimes with whole seconds in0..INT32_MAX; IDs and
hashes are strict native integers, never bool/coerced, with positive IDs and valid
nonzero signed64 hashes. Validate constructor-specific optional presence and all
decoded flags. Capture original storage observation/row id/created_at/kind,
account/client/plugin/work/run/handshake/API/schema/capability identity AND immutable
values/methods, self ID/hash, exact group/target input constructors/IDs/hashes,
human labels, full classification/title/about, target role/flags/date/rank/
subscription/promoter/inviter/admin mask, full self role/admin/restrictions,
default-rights presence/all flags/mask/date, known slow/TTL/notification settings,
coordination epoch and ORIGINAL admission time. Missing comparison evidence grants
no proof. Bound text≤32KiB each, Full/user/participant/ACK envelope≤1MiB,
chats/users≤256 each, updates≤512, App preview≤128KiB. No pagination/fanout or
partial proof after oversize data.

## Seventh family, shared lifetime and settlement

Reuse the SAME settings Service:4 actual App slots/nonwaiting account lane,
whole-thread lock and original storage binding; SAME actual native4/plugin pool,
account sync_lock and shutdown drain. Add this SEVENTH group proof family to the
existing combined≤64 registry, including invite choice contexts. Do not merge the
independent chat-flag proof budget or create another pool/ledger. No live proof
eviction; capacity returns safe read-only observations without proof or refuses
admission. Unknown/pending work is never evicted to admit another action.

Every admitted chats.get path, chats.set_flags, chats.set_auto_delete,
group.edit_title/about, group.set_slow_mode, group.invite_link,
group.set_permissions, contacts.list, members.preview_invite/members.invite,
members.preview_ban/members.ban and members.preview_admin/members.set_admin
invalidates ALL account metadata/slow/link/default-permissions/invite/ban/admin
authority BEFORE replacement, including failed reads and invitation choices.
At setter admission consume exact pair proof and invalidate siblings. Native
retains only detached selected-pair evidence. Extend UI chatSettingsWork,
capability fingerprints, count/close/revoke/cleanup coherently. members.list
remains an observation read-pool operation; it issues/renews no authority.
Explicit member refresh/filter/selection changes clear this UI review. Folder
work may contend on existing sync_lock within deadline without authority.

TTL60s starts at ORIGINAL preview admission BEFORE reads/network; no completion
clock, implicit setter preview or renewal. Mutation deadline includes lock wait,
fresh preflight, one dispatch and confirmation, clamped to original expiry.
Missing/expired/wrong-pair/wrong-state proof refuses with no mutation. Hold actual
slot/lane/thread/storage binding until real settlement after caller cancellation,
timeout or disconnect. Check original ownership around every await/adoption and
owned DB operation; never adopt replacement row/client/current-owner/self/caps.
Stop/reconnect/remove/recreate/self/caps/version/storage loss revokes authority
and drains actual work. Caller loss before dispatch prevents it; possible dispatch
preserves uncertainty during drain. Ending an outer waiter releases no unsettled
actual permit/directory.

Preserve Ghost behavior: preview emits no presence/typing/read receipt. No
contact/member/conversation/message/reference/outbox/cache writes, event ingestion,
synthetic service messages or invite disclosure. Retain ADR0060 Full redaction.
Internal readback issues no proof and never calls the issuance preview method.

## One raw attempt, rich target ACK and genuine targeted readback

Validate ORIGINAL raw inbound params before generated SDK models discard extras
or collapse absent/null. Require exact account/chat/user/admin fields and only
the operation's supported optional rights form; reject rank and all extras.
App context and native pair proof must independently match original scope/state,
submitted operation/rights and live capacity. Before dispatch repeat fresh
group/self/target Full and targeted role reads, comparing ALL original identity,
hash, label, rights, role, rank and setting counterparts. Validate counters/seq
without using changing member/read/online/usage counts as equality predicates.
Any drift, changed role, equality patch or lost authority refuses BEFORE mutation;
do not merge new facts into an old review or silently retarget.

Construct the exact detached whole expected mask described above and send exactly
ONE raw channels.EditAdminRequest with original InputChannel, original InputUser,
expected ChatAdminRights and rank=None(omitted wire flag). Keep request_retries=0,
connection_retries=0,auto_reconnect=false,flood_sleep_threshold=0. No helper,
EditChatAdmin, EditCreator, ban/restriction/default/rank write, second mutation,
retry/replay/outbox, compensation, migration, invitation/contact/link fallback.

Accept only exact pinned rich Updates/UpdatesCombined with strict bounded
vectors/date/seq and ordered seq_start, containing EXACTLY ONE matching
UpdateChannelParticipant: original channel/user IDs, actor_id=self, valid event
date/qts, via_chatlist=false, invite absent, previous participant exactly the
fresh preflight state, including fresh received masks. Require these new states:

| Operation | Exact new participant witness |
| --- | --- |
| Promote | ChannelParticipantAdmin(target),self=false,inviter absent,can_edit=true,promoted_by=self, supported expected mask, rank absent |
| Edit | ChannelParticipantAdmin(target), same self/editability/inviter/promoter/date/rank as original, exact expected whole mask |
| Demote | ChannelParticipant(target), rank/subscription absent, no admin/ban rights |

Promote/demote new participant dates must be valid; capture them from ACK and
require exact equality in targeted readback. They are constructor-transition
observations, not invented preservation of the old constructor's date or equality
to the event date. Edit preserves the original participant date literally.
No other target field is silently normalized. Fresh mask evidence is required
for both ACK admin states, including all unsubmitted flags. A target creator,
self-role, restriction/ban, left/nonmembership, invite/join or duplicate/conflicting
target transition cannot confirm. Validate unique matching full group/user/self
auxiliary rows against preserved identities/hashes/labels/classification/defaults;
auxiliary rows alone are never authority. Do not ingest returned updates.

Bare UpdateChannel, counts, service messages, empty/foreign rich Updates, short or
unsupported envelopes, UpdatesTooLong, Bool, dictionaries, truthiness and
NOT_MODIFIED are insufficient. This narrow witness may report unknown for a real
applied change; later equality never repairs insufficient ACK evidence.

After valid ACK ALWAYS issue genuine new targeted GetParticipant plus fresh
self/group/user and self-role preservation reads. Target must equal the exact ACK
new state, including date/promoter/editability/rank and fresh expected whole mask
where admin. Demotion must confirm ordinary membership, not left/absence/banned;
USER_NOT_PARTICIPANT is NOT success. Promotion/edit must confirm the expected
admin, not merely nonzero privileges. All unedited group/default/self/user/setting
counterparts remain original. ACK-only rows, cache, member-page role/absence,
requested values and count deltas cannot substitute. No list refresh or new proof
is returned. Emit literal native `{}` only after ACK AND targeted readback AND
original ownership/deadline checks.

Trusted exact-mutation Telegram rights/private/identity/creator/rank/fresh-admin
denials are definite refusal consuming proof; genuine not-modified/already-state
denials also refuse, never acknowledge. Generic translated/local errors are not
trusted Telegram denials. After possible dispatch, unsupported/malformed/lost or
contradictory ACK, timeout/cancel/disconnect, original lifetime/storage/identity
loss, mask/rank normalization, failed/mismatched readback or deadline exhaustion
is outcome_unknown/retry_safe:false, even after valid ACK. No auto retry,
promotion/demotion repair, rollback or later observation that relabels the receipt.

No server CAS, isolation, attribution of every concurrent change or rollback is
promised. Another admin can change role/rights/rank between preflight, whole-mask
write and readback; preserved original bits can overwrite an intervening change.
These comparisons detect some races, not every lost update. Do not claim to
prevent it or silently repair concurrent effects. The handler itself requests
only the reviewed role transition/bit patch and no rank/default/ban change.

## App review, receipts and focused acceptance

```ts
type AdminRights={change_info:boolean;delete_messages:boolean;ban_users:boolean;
  invite_users:boolean;pin_messages:boolean;add_admins:boolean;manage_call:boolean;
  manage_topics:boolean};
type GroupMemberAdminView={thread:Thread;userId:string;context:string|null;
  title:string|null;userLabel:string|null;kind:"supergroup"|null;
  state:"member"|"admin"|"unavailable";rights:AdminRights|null;
  grantable:AdminRights|null;rank:string|null;canSet:boolean;canDemote:boolean};
readGroupMemberAdmin({thread:Thread,userId:string}):Promise<GroupMemberAdminView>;
setGroupMemberAdmin({thread:Thread,userId:string,context:string,
  admin:boolean,rights:AdminRights|null}):Promise<null>;
```

All fields required, topicId=null. Strict App decode validates exact pair,
required-null presence and state/rights/grantable/authority consistency. Context
exists only for complete matching native evidence and actual original capacity.
Admin=true requires all eight UI draft values, with App forming the exact full
promotion map plus other:true OR nonempty changed-key edit patch from the retained
original. Reject no-change edits. Admin=false requires rights=null and canDemote;
native wire omits rights and rank. Both layers independently enforce grant ceiling
and original state, with their own one-use guarded evidence. No UI-provided map,
rank, hash or ID replaces that evidence. Native literal empty object becomes App
literal null; BOTH transports require literal null and nonreplayable mutation
behavior. Missing/undefined/object/truthy/false/lost possible-dispatch results are
unknown. Preserve invite/link object decoders and existing null-only setters.

Extend the Members panel with ONE explicit selected row in All/Admins and a
Check/Проверить action. No automatic first row, multiselect, arbitrary ID input,
person merge, profile/thread navigation side effect or list-role authority.
Unknown/deleted/unnamed/unsupported rows remain unavailable. A fresh check decides
the actual current role; it never silently changes an already-open review.

Use the fixed eight labeled switches, literal fresh labels/rank and disabled
ungrantable controls. No all-rights/reset toggle or raw map. Explain inherent base
admin access; add_admins explicitly delegates appointing other admins. Separate
immutable review shows original account/group/person labels and exactly Promote,
Change administrator privileges or Demote, with named before/after privileges and
the retained literal rank. Demotion explains removal of ALL admin privileges,
continued ordinary membership and no ban/removal. Do not offer demotion for a
present rank or unsupported privileges. Rank is read-only text, never HTML.

Explicit confirmation submits that exact pair/context/operation/draft revision.
Selection/filter/refresh/group/account/topic/capability/run/expiry changes revoke
review; never replace labels/context under it. Preserve selection and rights
drafts separately through remount/A→B→A, requiring a new Check/review before reuse.
Keep all message/file/contact/invite/default-permission drafts. RU/EN,
desktop/375px, keyboard/focus/hit areas remain required; bubbles stay left-aligned
and accent selection recolors accents only. No raw IDs/hashes/tokens/phone or
implementation details in the product flow.

Extend the SAME CoreClient group ledger: combined≤64 safe receipts across SEVEN
families. Retain immutable attempt id/thread/account/group/user labels, named
operation and reviewed safe before/after privileges/base meaning, phase
(pending|acknowledged|refused|unknown) and notice. No native user IDs/tokens/
hashes/ACK/contact/profile data in receipt payloads/logs/rendered text; internal
routing remains opaque. Captured labels survive renames/navigation. Evict only
acknowledged/refused, never pending/unknown; refuse new work at uncertain capacity.
Pending disables account-affecting mutation controls and duplicate submit through
actual settlement. Unknown survives refresh/remount/reconnect; another deliberate
attempt requires the existing separate-new-action acknowledgement AND fresh
Check/review. Refresh invalidates sibling authority and clears invite displays
while retaining drafts/receipts. A refreshed list never resolves uncertainty.

Root performs one focused contract review before builders. If accepted, implement
and review API1.6 protocol/null-preservation plus production admin-wire evidence
before dependent feature builders. Do not activate through API1.5, hidden getter
extras or mutation probes. This contract runs no local app/runtime/tests/builds/
dependency installs and touches no real account/session/data/VPN/power settings.

Focused acceptance must cover exact amended schema/SDK/registry/handshake and
required-null round trips; API1.5/malformed cap/method refusal; genuine received
unknown admin masks through production decoder; strict19 flags plus preserved
ban/default masks/dates; all nine promotion bits and eight patch mappings;
other/unsupported/null/rank forms, forum ceiling, no mask filtering; actor creator
vs add_admins/self/target.can_edit and whole-mask delegated ceilings; original
IDs AND hashes, rank empty/absent/text and every excluded peer/participant form.

Prove exactly one raw request and omitted rank flag, complete preflight counterpart
checks, actor/previous/new rich ACK with missing/duplicate/foreign/normalized/
short contradictions, genuine targeted readback for all three transitions,
date preservation versus captured transition dates, and no absence/demotion
shortcut. Cover definite refusal vs permanent unknown/nonretry, no repair/cache/
event/outbox effects, seven-family64 proofs/receipts and all invalidators,
original admission60s, actual4-slot/account-lane/thread/storage retention after
caller loss and stop drain, original self/client/row/run replacement, both
transports' null-only result, immutable review/drafts/receipts and A→B→A. Inspect
changed RU/EN desktop/375px/focus once; one combined same-source cloud Verify gate
follows the accepted implementation batch. No broader admin management is claimed.
