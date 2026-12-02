# ADR0067: original-owned existing group photo removal

Accepted after focused root contract review, 2026-12-02; dependent builders
implement this bounded contract. Base `071ceaf012edd6b1b1781c48ace869867e85207c` is verified main
(App107/nativeTelegram94,124 core-to-plugin methods, API1.7/database-schema15,
Verify46771803215, public fa4aabd1d55bd08399717901ee97049557002493). The owner
explicitly resumed feature work. This ADR changes no implementation or verified
count and does not claim that its future acceptance checks have run.

Remove ONE existing static current photo from an existing whole private unlinked
ordinary supergroup, including a forum parent. No basic/migrated/broadcast/public/
linked/giga/mono/community peers, topics, upload, replacement, historical-photo
deletion, profile/contact photos, video, avatar cache, file download, media
processing, group creation or other feature is included. Threads remain separate
per platform. Existing message/file/contact/group-setting drafts remain intact.

## Frozen seam and primary-source boundary

Keep the existing schema, registry, capability and DTO meanings unchanged:

```text
group.edit_photo({account_id,chat_id,path?:string|null}) -> Empty
capability group.photo; registry timeout_seconds=600; progress=true
chats.get({account_id,chat_id}) -> {conversation:Conversation}; capability chat.get
```

The frozen schema says **absent path removes the photo**; it permits literal
null without defining its meaning. This native subset accepts EXACT raw keys
account_id/chat_id, with path ABSENT. Present path:null is an explicit unsupported
form, not an undocumented removal alias; every non-null path, including an empty
string, is unsupported. Validate presence before generated SDK optional-default
decoding can erase it. Do not silently drop null or a path into removal. Refuse
extra keys/aliases/topic/context/hash/force/dry_run/coerced IDs before any network
work. Typed direct callers must preserve raw presence, or use the canonical
two-key removal form; an ambiguous optional-default object cannot authorize a
write. App always sends only the two canonical keys. Frozen open schemas remain
open; this is an explicitly narrower native implementation, not a schema edit.
Confirmed native success is literal `{}`; App success is literal null.

Pinned Telethon1.46.0/layer233 TL and generated receive/request sources establish:

```text
channels.EditPhotoRequest#f12e57c9(channel:InputChannel,photo:InputChatPhoto) -> Updates
inputChatPhotoEmpty#1ca48f57 = InputChatPhoto
chatPhoto#1c6e1c11(has_video?,photo_id:long,stripped_thumb?:bytes,dc_id:int)
chatPhotoEmpty#37c1011c = ChatPhoto
photo#fb197a65(has_stickers?,id:long,access_hash:long,file_reference:bytes,date:int,
             sizes:Vector<PhotoSize>,video_sizes?:Vector<VideoSize>,dc_id:int)
photoEmpty#2331b22d(id:long) = Photo
Channel.photo:ChatPhoto; ChannelFull.chat_photo:Photo
messageActionChatDeletePhoto#95e3fbef = MessageAction
```

[channels.editPhoto](https://core.telegram.org/method/channels.editPhoto) returns
the Updates union, including short forms; it does not promise a particular
photo event, request identifier, actor receipt or compare-and-set. Its
CHAT_NOT_MODIFIED is not standalone success. The empty input constructor has no
fields. PhotoEmpty **does** have an id; do not invent a parameterless PhotoEmpty
or require its id to equal the removed photo. The
[photo](https://core.telegram.org/constructor/photo) and
[chatPhoto](https://core.telegram.org/constructor/chatPhoto) observations are
distinct full/compact descriptions, not file paths.

Pinned official Desktop `c263e5aaf90b30ae928c9d053296b569165cdc75`
[PeerPhoto::clear](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_peer_photo.cpp#L560)
checks that the selected group photo is current, then sends one
channels.EditPhoto with InputChatPhotoEmpty and applies returned Updates.
Its separate basic-group, self-profile, historical-photo and upload paths are
outside this slice. Adopt the raw supergroup removal request, not cache mutation,
update ingestion, history deletion or upload machinery. Desktop's
[compact photo mapping](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L124)
clears on ChatPhotoEmpty; its
[full photo mapping](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_peer.cpp#L402)
treats PhotoEmpty as absence without treating its id as the deleted photo's ID.
Desktop allows broader ordinary-member metadata cases; this contract keeps the
creator/coherent change_info administrator subset of ADR0058/0066.

Private primary copies, source URLs, exact pinned versions and SHA256 provenance
are retained in the group-photo batch. TL/types and classification sources reuse
verified join-request/metadata primary copies; the actual generated channels
requests and pinned Desktop photo implementation were inspected too. Live docs
may describe another layer: pinned constructors win. No private paths, raw source
dump, real identities or account observations belong in this ADR.

## Existing pure read seam; no protocol amendment

Conversation.avatar_path is a cached/local-file observation, never current-photo
evidence. However Conversation.ext and the existing targeted, guarded chats.get
full-read path already carry fresh group metadata under ADR0058. They can safely
carry the minimal closed photo observation without a new pure method or DTO:

```text
Conversation.ext.telegram.group_photo EXACT {
  kind:"supergroup",
  state:"present"|"absent"|"unavailable",
  can_remove:boolean
}
```

Every field is required; reject extra keys in this new nested object while
preserving unrelated existing ext namespaces. Use the same fresh full observation
and at most one targeted self-participant read; no duplicate GetFullChannel just
to project the extension. Photo reading does not require group.edit or another
mutation capability. Fresh safe Conversation.title comes from that same result.
The photo feature requires actual chat.get + group.photo, both actually
registered/negotiated methods, native/App/UI implementation support, compatible
advertised API and actual InitializeParams.api_version major1/minor>=7 on the
original enabled connected nonreconnecting account/plugin run. Pin method and
capability identities and values; advertise group.photo only with this bounded
implementation active. Older plugins, missing/malformed extension, wrong API,
string/truthy caps or missing methods grant no photo authority. API remains1.7,
method count124 and database-schema15; no hidden getter params or capability
object, schema/SDK/registry/old DTO null-policy changes are proposed.

present means a coherent genuinely received supported static photo pair below;
absent means the coherent empty pair; neither state alone authorizes removal.
unavailable is a successful valid group read with a recognized unsupported photo
form, such as video, and can_remove=false. Failed/malformed/foreign/incoherent
subreads must not synthesize absent: omit the entire photo extension or fail the
read, preserving independently valid existing chats.get observations. Safe fresh
read-only title/kind/state may be shown without a proof. Missing extension is
unknown, never an empty photo. Nothing is reconstructed from cached ext, labels,
avatar.ready, dialogs, a missing path or default DTO values.

Only a complete supported present observation plus original authority/lifetime
and actual shared proof capacity may set can_remove=true and retain a native
photo proof. At capacity keep a safe read-only state with can_remove=false.
Absent state never issues a mutation proof and never sends an empty-photo request.

## Original group, actor and exact received photo

Reuse ADR0066's existing whole-group identity/liveness and received-rights
machinery, not an independent resolver. Require the original persisted same-account
conversation, kind=group, topicId=null, exact marked ID, positive channel ID and
original nonzero signed64 access hash, exact InputPeerChannel/InputChannel, exact
messages.ChatFull/ChannelFull with matching ID and one unique complete matching
Channel. Validate bounded auxiliary identities, no duplicate/foreign target or
min/empty/forbidden/left/basic/DM/self/user/bot or implicit parent/linked/migration
following. Require megagroup=true,broadcast=false, no public username or active
username, has_link=false, linked_chat_id absent, no migration/subscription/giga/
mono/community classification. Forum parent is allowed. Validate Channel's own
fields; it has no basic-Chat deactivated field. Join-request mode and pending
requests are permitted as in ADR0066; they are not photo authority or CAS tokens.

Within the SAME guarded job obtain fresh full get_me(), targeted GetFullChannel
and channels.GetParticipant for the exact current self. Self must be a complete
nonmin/nondeleted/nonbot User,self=true, exact host-authenticated ID and original
nonzero signed64 hash. Require Channel.creator=true with exact self
ChannelParticipantCreator, OR creator=false with exact self
ChannelParticipantAdmin,is_self=true,change_info=true. Channel.admin_rights must
cohere with targeted rights (creator absent or equal); Channel.banned_rights must
be absent. Preserve the entire received self role/mask/date/rank and all known
flags, not just change_info. Keep existing actual-receive admin/default-banned
mask provenance; no raw-fidelity claim from to_dict, bytes reserialization or a
detached constructed rights object, no request-local global decoder swaps.
Ordinary membership/default change_info allowance, another admin bit, a successful
read or cached permission never substitutes. Server authorization remains final.

For present, require exact actually received Channel.photo=ChatPhoto and
ChannelFull.chat_photo=Photo from that fresh successful RPC. Require matching
positive signed64 photo IDs and positive strict32-bit dc_id; original nonzero
signed64 Photo.access_hash; bounded actual bytes file_reference/optional
stripped_thumb; valid native photo date; exact literal flag types,
ChatPhoto.has_video=false and Photo.video_sizes ABSENT. A present video_sizes
vector, even empty, is outside this initial static subset. Validate all received
PhotoSize constructors and their literal typed fields, including empty/cached/
stripped/path/progressive forms; require at least one ordinary PhotoSize or
PhotoSizeProgressive with positive dimensions, valid nonnegative byte sizes and
strictly increasing nonempty progressive sizes where applicable. These are local
supported-subset checks, not claims about every server-valid photo.

Keep immutable detached scalar/byte facts for ALL pinned decoded photo fields:
constructors, IDs/hashes/dc/date, file_reference, has_stickers, compact has_video,
stripped_thumb presence and exact bytes, ordered size constructors/every field,
and video_sizes absence. Validate on the original received objects before
detaching. Compare this ENTIRE observation before dispatch, including presence
versus empty bytes/vectors; no ID-only equality or adopting a refreshed file
reference underneath review. No photo decoding, rendering, download, cache write,
thumbnail processing or asset path is needed. This is full pinned decoded-field
evidence, not a claim of unknown raw TL flag preservation or a server version.

For absent, require exact Channel.photo=ChatPhotoEmpty AND exact
ChannelFull.chat_photo=PhotoEmpty with a strict signed64 id. The constructor pair
proves observed absence; the PhotoEmpty id is validated but is not a request ID,
old-photo echo or invented zero requirement. A mixed present/empty pair, mismatched
IDs/DCs, missing fields, dictionaries/truthy stand-ins or unsupported constructors
are not absence and cannot produce authority.

Capture and compare original self identity/classification, input/group
constructors/IDs/hashes, all supported classification flags and username state,
title/about, creator/admin/self-role facts and entire received masks, default
rights presence/mask/all decoded flags/until_date, slow-mode flags/seconds,
TTL and notification settings using the existing complete settings comparisons.
Validate read/participant/online/PTS/pending counters without comparing them as
versions. No roster scans, invite-link fetch, requester scans, member changes or
renewal of other group proofs is needed. Missing preservation evidence grants no
write proof; no silent normalization or merging replacement facts into review.

## Ninth family; unchanged shared lifetime and drain

Extend the SAME original-group authority family and CoreClient group ledger from
EIGHT to NINE; combined capacities remain64. Every photo context/receipt shares
the existing count/prune/token-collision/close/revoke/cleanup paths, including
invite choices and join-request cursors/selection/pair contexts. Independent
chat-flag proofs retain their own rules. Never evict live authority or pending/
unknown receipts to make space. Safe read-only projection is allowed at capacity;
refuse a new action if its full receipt cannot be retained.

Use the SAME settings Service's4 actual App jobs, nonwaiting account lane,
whole-thread lock and original AccountStorageObservation/binding; SAME actual
native4/plugin pool/account sync_lock and shutdown drain. No photo/upload pool.
TTL60s starts at ORIGINAL chats.get admission BEFORE lock wait/network, not
projection or review creation. Submission consumes the exact one-use proof before
sibling invalidation; its deadline includes preflight, one mutation and readback,
clamped to the original expiry. The frozen600s/progress registry entry stays
unchanged; it does not renew or widen this removal job's60s lifetime and is no
reason to invoke upload/progress machinery or fabricate a progress event.

Every admitted chats.get, chats.set_flags, chats.set_auto_delete,
group.edit_title/about/photo, group.set_slow_mode, group.invite_link,
group.set_permissions, contacts.list, members.preview_invite/members.invite,
members.preview_ban/members.ban, members.preview_admin/members.set_admin and
join_requests.list/preview_answer/answer invalidates ALL nine account group
authorities/choice contexts BEFORE replacement, even on failure. Extend the SAME
UI chatSettingsWork and immutable capability/method fingerprint. Retain only the
selected consumed proof's detached facts for its actual job. members.list remains
observation work with no group proof; explicit refresh/selection/navigation also
closes this review. A failed refresh never restores an old proof.

Pin original account/client/plugin/work/run/handshake/API/schema/caps/methods and
immutable values, full authenticated self, storage observation/row id/created_at/
kind, scope, safe labels, group/rights/settings/photo facts, coordination epoch
and original admission. Recheck that ORIGINAL owner around EVERY await, adoption
and owned DB operation. Caller cancellation/timeout/disconnect does not release
actual lane/thread/slot/storage binding before real settlement. Stop/reconnect/
remove/recreate/self/client/caps/version/storage/row loss revokes authority and
drains actual work; no current-owner fallback. Caller loss before dispatch
prevents it; possible dispatch preserves uncertainty during drain.

Local refusal bounds: text<=32KiB each; Full/participant/ACK envelope<=1MiB;
chats/users<=256 each; ACK updates<=512; photo sizes<=32, each progressive list<=32;
file_reference<=4KiB, each received thumbnail/size byte string<=64KiB, total photo
facts<=256KiB; App result<=128KiB. No partial proof, silent truncation or hidden
fetch fanout. Ghost reads emit no presence/typing/read receipts. This feature
writes no conversation/contact/member/message/reference/outbox/avatar cache,
ingests no returned Updates and fabricates no service messages. Its internal
readback issues no action proof and never calls public refresh to renew one.

## One raw attempt, strict RPC ACK and genuine absence readback

Direct native callers ALSO need the original live native photo proof. App
independently binds its one-use context to the original immutable removal review.
Re-resolve and freshly repeat full self/group/self-participant/photo observations
under the original guard immediately before dispatch; compare ALL original facts
above, including the complete exact current photo. Absent/replaced/changed photo,
rights/settings/label/identity drift or expiry refuses BEFORE mutation. There is
no implicit new preview, equality shortcut, renewed deadline or absent-photo
no-op mutation.

Send exactly ONE raw channels.EditPhotoRequest with the ORIGINAL InputChannel
and exact InputChatPhotoEmpty(). There are no flags/photo IDs/file paths on that
empty constructor and no photo CAS parameter on the request. Configure
request_retries=0,connection_retries=0,auto_reconnect=false,flood_sleep_threshold=0.
No high-level edit-photo helper, EditChatPhoto, Photos.* method, upload/download,
history deletion, fallback, second mutation, repair, rollback, migration, outbox
or restart replay follows.

Accept RPC acknowledgement ONLY as an exact pinned bounded Updates or
UpdatesCombined returned by THAT invocation. Validate every vector member as an
actual pinned constructor, strict native dates/nonnegative int32 sequence values,
ordered seq_start<=seq, distinct auxiliary identities and service-message
identities and all relevant references. Empty updates/users/chats vectors are
allowed as an RPC ACK: the published method promises its result, not a unique
photo-removal event. Bool/dict/truthiness/short/UpdatesTooLong/wrong/malformed
envelopes are insufficient. No raw update is ingested.

Optional target Channel evidence must match the original identity/classification/
rights/settings fields its constructor supports, including optional presence/
absence, and have exact ChatPhotoEmpty.
Optional target photo service evidence must be one coherent bounded
UpdateNewChannelMessage with exact MessageService peer=original PeerChannel,
MessageActionChatDeletePhoto, valid positive message ID/date/PTS fields and exact
from_id=PeerUser(original self). Reject duplicate/conflicting/foreign target
photo evidence, ChatEditPhoto/replacement evidence, another actor, or unsupported
target-photo forms as unknown; do not silently filter contradictions away.
Unrelated well-formed auxiliary entries grant no authority. A bare UpdateChannel
is only an observation, never proof of absence. Neither a target Channel row nor
a deletion service message is mandatory, and neither replaces the next read.

After valid ACK ALWAYS perform genuinely new full get_me(), exact
GetFullChannel and targeted current-self GetParticipant within original lifetime
and ownership. Require the coherent empty constructor pair above plus ALL
original identity/classification/title/about/role/rights/defaults/slow/TTL/
notification preservation checks. No request values, ACK rows, cached avatar,
missing path, UI refresh or later independently observed update substitutes.
Missing/denied/partial/foreign/malformed read, permission loss, surviving/replaced
photo or changed counterpart cannot confirm. Only valid ACK AND exact required
fresh post-state AND preservation/lifetime emit `{}`.

This is explicitly RPC acknowledgement plus observed post-state. Success means
“Telegram acknowledged removal; a fresh group read shows no current photo.” It
does not prove sole causation against another administrator or another session
of this account. Telegram exposes no request incarnation, photo-generation token
or server CAS here. Another client can replace/remove/reassign an observationally
identical photo between preflight and write, or change it again after readback;
complete race detection, isolation, lost-update protection and rollback are not
promised. Do not invent a target actor event or claim the exact original photo
was atomically compared by Telegram. Stronger guarantees would block this slice
on primary evidence and require root to change scope, not a hidden implementation
weakening.

Trusted genuine exact-mutation Telegram rights/private/identity denials and
CHAT_NOT_MODIFIED are definite refusal consuming the proof, never acknowledged
equality. Generic translated/local errors are not trusted server denials. After
possible dispatch, lost/unsupported/conflicting ACK, timeout/cancel/disconnect,
readback failure/drift or deadline/ownership loss is
outcome_unknown/retry_safe:false EVEN after valid ACK. No retry or repair follows.
Later absence/readback can never upgrade that receipt or restore its proof.

## Exact App contract and immutable named native review

```ts
type GroupPhotoView={thread:Thread;context:string|null;title:string|null;
  kind:"supergroup"|null;state:"present"|"absent"|"unavailable";canRemove:boolean};
readGroupPhoto({thread:Thread}):Promise<GroupPhotoView>;
removeGroupPhoto({thread:Thread,context:string}):Promise<null>;
```

All App params/results are exact closed objects with every field required and
topicId=null. title/kind/context nulls are explicit on BOTH transports, including
typed wrappers: unknown cannot merge a cached title/context into fresh evidence.
No native photo ID/hash/file_reference/bytes/path/flags or DTO extras project to
App/UI. A valid read-only observation retains safe fresh title/kind/state with
context=null and canRemove=false. Old/missing/malformed support yields null
title/kind/context,state=unavailable,canRemove=false, never absent. context exists
iff supported present evidence, native/App authority and actual capacity all
match; a nonblank safe fresh group title is required for action.

The native account settings modal adds “Group photo” / “Фото группы”, explicit
“Check current photo” / “Проверить текущее фото”, read-only present/absent/
unavailable state and one “Remove group photo” / “Удалить фото группы” control.
No file chooser, image preview, cropper, avatar download or upload progress.
Check is pure; opening the modal or reading state never dispatches removal.
Pressing Remove opens a SECOND immutable named review showing the captured human
account/group labels and exactly the removal operation. Explain “Remove the
current group photo for everyone?” / “Удалить текущее фото группы для всех?”
without promising deletion of historical media or recovery. Separate explicit
Remove/Удалить confirmation submits the exact original thread/context/operation/
review revision; Cancel/Отмена is safe and initially focused. Render untrusted
labels as literal text, no markup/link activation or raw IDs/tokens/file data.

Never replace the context under an open review. Refresh/selection/account/group/
topic/run/capability/expiry changes revoke and close it. Preserve only harmless
panel/operation drafts through remount/filtering/A→B→A; a new Check/new review is
required. Existing message/file/contact/invite/default-permission drafts and
uncertain receipts survive; sibling invalidation clears authority and bearer-link
displays without silently discarding their drafts. Pending blocks duplicate and
account-affecting actions until ACTUAL settlement, even if the caller leaves.

Extend the SAME CoreClient group ledger's combined64 safe receipts to nine
families. Retain immutable attempt id/thread, captured account/group human labels,
remove operation, phase pending|acknowledged|refused|unknown and safe notice. No
photo payload/ID/hash/path, raw ACK, proof token or bearer link in receipt/log/
rendered text. Labels survive later rename/navigation. Only acknowledged/refused
receipts may be evicted; pending/unknown cannot be dropped. Unknown survives
refresh/remount/reconnect and is never resolved from a new empty observation.
Another deliberate new action requires the existing separate-new-action
acknowledgement plus fresh present Check/review; it is never offered as a retry.

Both transports mark removeGroupPhoto nonreplayable and require literal null.
Missing/undefined/object/truthy/false/lost possible-dispatch results are unknown,
retrySafe:false. Keep existing unrelated result decoders unchanged. Acknowledged
UI text states the honest ACK+fresh-absence boundary; refusal asks for deliberate
new review, unknown clearly says removal may have happened and is not retried.
Provide RU/EN keyboard/focus restoration, Escape cancellation before submit,
visible busy/disabled/read-only explanations, desktop and375px usable hit areas.

## Focused acceptance after root review

No builders start before root reads/reviews this ADR, especially the existing
ext seam, null refusal and ACK-plus-observed-state causal limit. No protocol
foundation change is needed; reject an implementation that casually edits frozen
schema/registry/DTOs or adds an unnecessary preview API.

Focused source/fixture acceptance must cover exact raw omitted/null/non-null path
and extra-key behavior before SDK decoding; current1.7/old API/cap/method/run
gates; required-null App round trips on both transports; unchanged600s/progress
registry versus original60s job lifetime. Cover genuine received full/compact
photo/empty pair, PhotoEmpty id semantics, every pinned static size field, absent
versus empty bytes, complete file-reference/size drift, video/unsupported/missing/
incoherent/duplicate/foreign forms, and no cached-avatar authority.

Cover private unlinked ordinary supergroup/forum-parent gates; excluded peer/
topic/migration/subscription classes; genuine fresh self and coherent creator/
change_info targeted role versus ordinary/default/other-bit authority; entire
received rights/defaults/settings preservation. Cover shared ninth-family64
capacity/collision/pruning and EVERY existing invalidator in BOTH directions;
same actual4 jobs/account lane/thread/storage lock, original admission/expiry,
caller loss/deadline/stop drain and original run/client/self/storage/row replacement.

Prove no absent-photo dispatch or implicit renewal; one exact raw request with
InputChatPhotoEmpty and original InputChannel; no high-level helper/upload/cache/
ingestion/repair/retry. Cover rich empty RPC ACK, every bad/short/duplicate/
conflicting optional target photo ACK, optional actor evidence, fresh full
dual-empty readback plus untouched preservation, denial/not-modified/refusal and
permanent possible-dispatch unknown. A later absent observation must not upgrade
an unknown receipt or dispatch another removal.

Use meaningful RU/EN desktop/375px fixtures for first fresh-photo state form and
named removal review, read-only/absent/unavailable controls, long literal labels,
focus/hit-area/geometry, pending/refusal/unknown/receipt retention and A→B→A
drafts without IDs/file payload leakage. Inspect six first captures once:
RU desktop form/review, EN desktop review, RU375 review, EN375 form/review. Do not
multiply captures across unchanged themes; later inspect only concrete changed
failures. One combined same-source Actions
Verify gate follows the accepted implementation batch; no count is promoted here.
This source-only contract performs no local runtime/tests/builds/dependency
installs, real-account/session/data, legacy, display, VPN or power changes.
