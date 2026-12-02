# ADR0069: original-owned explicit private group creation

Accepted for implementation after focused root review, 2026-12-02. Base
`7d37f65fdcd1ceb04f133c22c7486f2b7ed83507` is verified main after ADR0068
(App116/nativeTelegram96 of125 core-to-plugin methods, API1.8/database-schema15,
Verify46892902406, public34de969). The owner explicitly resumed continuous work;
the application remains unfinished. This document changes no implementation,
capability, schema, registry, UI or verified count. Protocol foundation may start;
dependent consumers wait for its focused source review.

Create ONE ordinary private **basic group**, with the original authenticated
account as creator and exactly ONE explicitly selected existing ordinary contact
as initial member. The user supplies its title. Use that account's freshly
observed default auto-delete period, reviewed before creation. Description and
photo are absent from this profile. No existing group/chat is edited or reused.
No channel/supergroup/forum/public/linked/geographic/giga/mono/community group,
migration, batch, invite link, joining, contact creation, member repair, upload,
message send, forwarding, rollback or deletion is included. Platform threads stay
separate. Photo/file chooser permits grant no creation authority.

## Frozen mutation and primary evidence

Keep these existing meanings and entries unchanged:

```text
group.create({account_id,title,user_ids,kind?:"group"|"channel"|null,about?:string|null})
  -> {chat_id:Id}; capability group.create; timeout_seconds=60; progress=false
contacts.list({account_id,...existing params}) -> existing contacts result
chats.get({account_id,chat_id}) -> {conversation:Conversation}; capability chat.get
```

`schemas/methods/groups.json` requires account_id/title/user_ids; IdList permits
an empty array at the schema level. Rust `GroupCreateParams/Result` in
`crates/ch-protocol/src/methods.rs` preserves optional kind/about, but normal
Option decoding collapses omitted and null. Neither the schema nor its broad
kind enumeration requires every native implementation to support every profile.
The present Telegram plugin does not implement/advertise group.create.

Pinned Telethon1.46.0/layer233 TL and generated requests/result/receive types give:

```text
messages.createChat#92ceddd4 users:Vector<InputUser> title:string
  ttl_period:flags.0?int -> messages.InvitedUsers
messages.invitedUsers#7f5defa6 updates:Updates missing_invitees:Vector<MissingInvitee>
missingInvitee#628c9224 user_id:long premium_would_allow_invite? premium_required_for_pm?
messageActionChatCreate#bd47cbad title:string users:Vector<long>
messages.getFullChat#aeb00b34 chat_id:long -> messages.ChatFull
messages.getDefaultHistoryTTL#658b7188 -> DefaultHistoryTTL
defaultHistoryTTL#43b46b20 period:int
```

The [official creation method](https://core.telegram.org/method/messages.createChat)
requires user identities and title, has an optional TTL, and returns InvitedUsers.
It has no description, photo, send-as, random_id or idempotency key. Official
[direct-invite semantics](https://core.telegram.org/api/invites#direct-invites)
allow missing invitees alongside updates about a created group. A missing person
does **not** prove that no group was created. Privacy/Premium observations grant
no permission to send a link, buy anything or make another creation attempt.

The [default TTL read](https://core.telegram.org/method/messages.getDefaultHistoryTTL)
observes the setting applied to new chats. Omitted TTL is not evidence that
auto-delete is off. The pinned serializer distinguishes strict integer0 from
literal False: an explicitly supplied integer0 has the TTL flag set and is
serialized. Preserve that distinction; no falsy/default shortcut may omit it.

Pinned official Desktop `c263e5aaf90b30ae928c9d053296b569165cdc75`
[GroupInfoBox::createGroup](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/add_contact_box.cpp#L725)
excludes self from the input users, sends messages.CreateChat with explicit TTL,
and receives InvitedUsers. Its ChatCreateDone uses rich Updates/UpdatesCombined
chat rows and separately handles missing invitees. Adopt that method/result
distinction and explicit contact selection. Its first-chat heuristic, optimistic
update application, photo upload, UI success callback, fallback and broader
group/channel flows are not confirmation evidence for this contract.

The pinned basic Chat/ChatFull/ChatParticipants constructors provide a complete
basic-group roster for [GetFullChat](https://core.telegram.org/method/messages.getFullChat).
The [creation service action](https://core.telegram.org/constructor/messageActionChatCreate)
has title and user IDs; documentation does not promise its presence in every
creation response or specify creator inclusion in that vector. The supported
ACK subset below is deliberately narrower than the protocol result union.
If Telegram returns a Channel or another newer creation form, refuse confirmation;
never follow a migration or reinterpret it as the reviewed basic-group profile.

Exact private primary copies and SHA256 provenance are retained in the creation
batch: reused pinned TL, generated messages requests/results and basic types,
newly fetched pinned Desktop creation source and official current method pages.
Pinned constructors win over a different live documentation layer. No private
paths, real identity/account observations or raw source dump belong in this ADR.

## Exact supported input; necessary pure preview amendment

Native creation accepts EXACT raw keys `{account_id,title,user_ids,kind}`, with
kind literal `"group"` and user_ids a one-element array of the chosen canonical
positive signed64 decimal user ID. account_id is the original canonical account
ID, never an alias/local placeholder. Reject missing/null kind, channel, every
present about (including null/empty), empty/multiple/duplicate user arrays,
self/noncontact/bot/deleted identities, numeric/coerced IDs and all extra keys.
This includes chat_id/topic/context/hash/description/photo/path/ttl_period/
send_as/random_id/dry_run/force. Validate RAW presence, duplicate JSON members and
types before SDK optional decoding can discard them. App emits exactly these four
keys. Frozen open params/results and old null policies remain unchanged globally;
this is an explicit narrower native subset, not a rewrite of the frozen schema.

Title is exact reviewed Unicode text: nonblank, at most128 UTF-16 code units,
also at most32KiB UTF-8, no unpaired surrogate, control character, NUL or the
existing unsafe bidi controls. Apply the same predicates in Native/App/UI.
Reject invalid input; do not silently trim, normalize, truncate or prepare a
different title after review. Returned title inequality cannot trigger a rename.

contacts.list supplies choices; it does not bind a title, fresh selected user,
authenticated creator or default TTL. contacts.info does not bind a creation
intent. No existing chat exists for chats.get/member preview. Therefore add ONE
pure method as an explicit protocol prerequisite, only after root accepts this
contract; do not use a dummy chat, hidden getter params, old invitation proof,
empty creation request or photo preview as a substitute:

```text
group.preview_create.params EXACT {account_id,title,user_id}
group.preview_create.result EXACT {
  title:string, user_id:Id, user_label:string|null,
  kind:"basicGroup"|null, auto_delete_seconds:integer|null, can_create:boolean
}
core_to_plugin; capability group.create.preview; timeout_seconds=60; progress=false
```

Every field is required; nullable fields retain explicit null on both transports
and generated SDK codecs. No context/native user hash/phone/privacy payload or
chat ID is returned. title/user_id exactly echo the validated intent, not a
server-created chat. auto_delete_seconds is strict0..2147483647 when observed.
Only a complete supported observation and retained native proof may return
can_create=true, with nonnull safe user_label/kind/TTL. Valid unsupported reads
may return safe observations with can_create=false; malformed/failed/foreign
reads fail rather than synthesize eligibility. A boolean DTO is not the proof.

Introduce only the necessary additive API minor1.9 negotiation, schema/SDK/
registry/conformance/docs coverage for this pure method and boolean capability
group.create.preview, plus the optional settled-refusal error detail and strict
creation-specific normalization defined below. Keep database-schema15 and frozen
group.create/result/registry timeout/progress unchanged. The amendment adds one core-to-plugin
method; candidate126 is arithmetic, not verified support. Do not invent another
mutation, source callback, host byte service, generic preview or storage schema.

Advertise group.create and group.create.preview only with their actual handlers,
strict decoder, pinned transport, App/UI support and the accepted amendment.
Require original actual InitializeParams.api_version and advertised plugin API
major1/minor>=9, genuine negotiated/registered preview/create/contacts.list/
chats.get and literal true contacts.list/chat.get/group.create/group.create.preview.
Pin method identities/metadata/handler identities and immutable capability values.
An old1.8 peer, missing method, malformed/truthy capability or convenience version
field leaves creation unavailable; existing verified features remain supported.

## Fresh original account and explicit contact

Creation has an account scope, **not an existing Thread**. App captures the
original persisted enabled AccountRow identity/birth/plugin,
AccountStorageObservation, genuine authenticated host self **ID**, safe human
account label and original run/client/plugin/connection/handshake/API/schema/
caps/method identities and immutable values available at its boundary. App/Host
do not receive or require self/contact access hashes or full native User facts.
Those fresh hash-bearing facts and the actual native work/client/sender identity
are Native-only, retained and compared there as specified below. No new hash
export is introduced, and App self_id/DTO claims cannot mint native evidence.
No invented conversation row, selected chat, folder, sender display name,
DTO accountId, title match or cached input_peer=True establishes this ownership.
The original SDK RequestContext must be the genuine outstanding request for this
account/method/connection and retained until actual response/EOF settlement.

Fresh preview reads in the SAME guard: raw users.GetUsers([InputUserSelf()]) for
one complete nonmin/nondeleted/nonbot User,is_self=true matching host self ID
and nonzero signed64 access hash; targeted users.GetFullUser for the selected
canonical InputUser; messages.GetDefaultHistoryTTL. Resolve the candidate only
from an original observed InputPeerUser/InputUser with exact ID+hash and refuse
drift; cache data is an input reference, not fresh eligibility. Do not resolve a
username/phone, scan dialogs, call high-level contact helpers or import a contact.

Require a complete exact users.UserFull/full UserFull.id and one unique matching
full User with contact=true,is_self=false,min=false,deleted=false,bot=false and
blocked=false. Validate all pinned fields used by ADR0063's user/self facts,
including first/last/username, mutual_contact/Premium/contact_require_premium,
privacy flags and original access hash. Require a safe fresh nonblank human label;
never use a raw ID as its replacement. Validate bounded auxiliary identities and
strict booleans. Capture immutable detached scalar facts, constructors, flags,
nullable presence and labels; a detached or synthetic DTO never supplies genuine
received evidence. DefaultHistoryTTL must be exact, strict nonnegative int32.

App choice reads use the existing bounded pure contacts.list seam, original
account owner and same settings lane. Preserve its other consumers. Validate
the entire bounded input before selecting eligible ordinary contacts; limit256
and1MiB, no next_cursor except absent/null, no partial truncation/pagination claim.
Project only userId/label/optional literal username. A fresh App choice context
binds that account, original admission/expiry and exact immutable choices; title
entry itself is harmless draft state. Preview consumes the exact selected choice
context. Native preview freshly proves the selected person is still a contact;
the App context or contacts DTO cannot replace that read. A direct native caller
also needs the native creation preview before creation.

Native retains one bounded account creation proof keyed to exact title/selected
ID/kind/absence-of-about, Native-only full original self/contact/TTL/owner facts
and Native deadline. App retains its own original host self ID/owner metadata,
safe preview projection and App deadline, never copies Native's hash-bearing facts.
Frozen create carries no proof token: match and consume the stored exact intent;
an unrelated native invocation with equal raw data cannot bypass its one-use
original live proof. App independently binds its opaque context/review revision
to that same intent. A failed preview revokes old authority, never repairs it.

## Tenth family, original deadline and actual work lifetime

Creation choices/proofs/receipts join the SAME group ledger as a TENTH family:
metadata, slow mode, invite links, default permissions, member invitation, ban,
administrator, join requests, photo removal/upload, creation. Combined proof and
safe receipt limits remain64 in their existing layers; creation is not another64
or a separate allocator. Include count/prune/token-collision/revoke/close/cleanup
paths and invitation choices/join-request cursor/selection/pair/photo variants.
Never evict live authority or pending/unknown receipts for capacity. Refuse before
remote work if a complete attempted-creation receipt cannot be retained.

Use the SAME actual4 App settings jobs, nonwaiting account lane,
AccountStorageObservation/binding, native4/plugin pool/account sync_lock and
shutdown drain. Account-scope creation needs no fake existing-thread lock. The
same account lane excludes existing-thread settings/membership work. After a
confirmed new ID, any local targeted read/ingestion/open uses the existing real
whole-thread coordination for that exact new thread, with consistent lock order
and no waiting cycle. No creation pool, upload/source permit, FD or filesystem
lease survives the human choice/review wait; retained proofs are metadata only.

There are independently fixed **per-layer** monotonic bounds, not a shared clock.
App choice expiry is its ORIGINAL choice-read admission+60s. App preview expiry
is its ORIGINAL preview admission+60s, before lock wait/network/DB work. Preview
requires the App choice still live; it does not extend that choice. App final
work, confirmation and ingestion use the minimum of that App preview expiry and
App final admission+60s. They may not publish a new create request or adopt a
read/DB result after that bound. App retains no Native deadline or hash facts.

Native independently fixes its proof expiry at its ORIGINAL preview request
admission+60s, before every await. Native final preflight, one write and internal
readbacks use the minimum of that Native preview expiry and Native create
admission+60s. Host registry60s is its separate operation-wait bound; neither
Host timeout nor SDK waiter cancellation proves the actual native work stopped.
No Create/progress/result renews any layer's preview expiry. Internal native
postreads issue no action proof. A separate canonical App chats.get used below
does not yield any App mutation context or renew this creation proof.

App preview admission normally precedes Native preview admission. Frozen create
has exactly four keys and carries no deadline/remaining budget; no cancellation
or error JSON supplies a cross-layer deadline attestation. Thus an already
published/admitted Native request MAY still dispatch creation within its own
original bound after App expiry, if cancellation has not genuinely reached and
vetoed that sender first. App must retain unknown/nonretryable semantics and
actual drain ownership in this case, not claim its earlier expiry prevented
remote creation. A late success/refusal/result cannot upgrade an already unknown
receipt or authorize late App ingestion/open. This contract does not promise a
global minimum deadline enforced before every Native send; no new deadline
transport mechanism is proposed.

Every admitted chats.get/set_flags/set_auto_delete, group.edit_title/about/photo,
group.set_slow_mode/invite_link/set_permissions/preview_photo, contacts.list,
members.preview_invite/invite/preview_ban/ban/preview_admin/set_admin and
join_requests.list/preview_answer/answer invalidates ALL TEN account group
authorities/choices BEFORE replacement, even on failure. New preview_create and
create invalidate all existing families too. Submit consumes its exact chosen
proof BEFORE sibling invalidation; only detached facts for that actual job remain.
Extend the SAME UI chatSettingsWork/capability fingerprint and CoreClient ledger.
members.list stays observation-only. Explicit refresh/navigation/account/run/
support/selection/title/expiry changes close this immutable review. A failed
refresh never restores a proof; harmless drafts and uncertain receipts survive.

Recheck the ORIGINAL owner around EVERY await, sender invocation, adoption and
owned DB operation. Client/sender/connection/self/caps/method/API/storage/account
birth loss, reconnect/stop/remove/recreate or shutdown revokes and drains actual
work. Retain the same jobs/lane/lock/storage binding until the underlying sender,
RPC, local read/ingestion and callbacks really settle, despite caller loss or an
outer timeout. Cancellation must not manufacture settlement. Each layer's own
deadline vetoes its future sends/adoption within that layer; it never releases a
live sender future, claims the other layer stopped, or adopts a current
replacement owner. Caller loss genuinely observed by the Native guard before
its sender publication prevents that send. App caller loss alone is not proof
that Native observed it; already-published work follows the per-layer bounds
above and preserves uncertainty while actual work drains.

Bounds: each text<=32KiB; each native self/user/Full/dialog/default-TTL/ACK
envelope<=1MiB; chats/users<=256 each; ACK updates<=512; basic roster<=512;
App choices/review/result<=128KiB. Exactly one chosen contact; no roster/contact/
dialog pagination or implicit fanout. Counters/dates/seq/PTS must have strict
native types/ranges. Reject duplicate/foreign target or auxiliary identities,
oversized/missing/partial/unsupported evidence without a partial proof. Ghost
reads emit no presence/typing/read receipt or message. No avatar/media IO occurs.

## One raw creation, strict new identity and genuine post-state

At final admission validate raw intent, consume the proof and freshly repeat
self/contact/default-TTL reads under its original guard. Compare ALL reviewed
identity/hash/classification/labels/known privacy/flag/presence/TTL/owner facts.
Any drift, missing evidence, selected self/deleted/bot/noncontact/blocked user,
expired context or capacity loss refuses BEFORE creation. No implicit new review.

Send exactly ONE raw messages.CreateChatRequest(users=[ORIGINAL InputUser],
title=EXACT reviewed title,ttl_period=ORIGINAL observed strict integer period).
Do not include InputUserSelf in users; creator is the actual authenticated
original sender, not a caller field or send-as value. Integer0 is explicit,
not False/None. No about/photo/member second request or account-default edit.

Pin Telethon1.46/layer233, original actual MTProtoSender/send/receive behavior and
request constructors. Require request_retries=0,connection_retries=0,
auto_reconnect=false,flood_sleep_threshold=0. Use the actual original raw sender
with one request-local received holder, preserving the original serializer and
preventing Telethon own-update ingestion, as proven for ADR0068's transport
mechanism. This may be factored into a neutral helper, but **no photo boundary,
capability, parent/source permit or source callback is borrowed as authority**.
Use the same genuine sender-settlement discipline for self/user/TTL/Full/dialog
reads. Do not route creation through high-level client.__call__ resolution,
retry/sleep/DC migration/entity-cache writes, helpers or automatic reconnect.
No second send, repair, rename, invitation, leave/delete, rollback, outbox or
restart replay follows any result.

Accept acknowledgement ONLY as exact pinned messages.InvitedUsers returned by
THAT invocation, with missing_invitees=[] and nested exact bounded Updates or
UpdatesCombined. Validate all vectors as pinned constructors, strict dates and
nonnegative int32 seq/PTS fields, seq_start<=seq, distinct auxiliary identities
and service identities/references. Bare Updates, bool/dict/truthy/short/
UpdatesTooLong, empty/foreign rich evidence or an arbitrary first chats row cannot
identify a created group.

Require exactly ONE coherent new target full Chat (not Channel/Forbidden/Empty),
positive signed64 ID, creator=true,left=false,deactivated=false,migrated_to
absent, exact reviewed title and participants_count=2. Require canonical marked
PeerChat ID and exact round trip through the pinned ID mapper; reject IDs that
resolve as a different peer class. Capture that ID only from the actual response,
never title search, requested values, a guessed negative ID or an existing chat.
Validate all pinned Chat fields, including photo, date/version, admin/default
rights and flags. No public/group subtype is inferred from DTO kind alone.

Require exactly ONE target UpdateNewMessage containing actual MessageService,
positive int32 message ID, valid date/PTS/pts_count, peer_id=PeerChat(new ID),
from_id=PeerUser(original self), and MessageActionChatCreate with exact reviewed
title. Its duplicate-free users vector may be exactly `[chosen]` or the two IDs
`{self,chosen}` in either order; no outsider or missing chosen ID is accepted.
This explicit compatibility subset avoids inventing creator-inclusion semantics;
the full roster below is mandatory. Reject topics/reply headers, foreign sender,
conflicting/duplicate creation witness or target membership removal/migration/
title/about/photo/rights changes. Optional target ChatParticipants evidence must
cohere with the two reviewed identities and creator/member roles. Unrelated
well-formed auxiliary updates cannot substitute for either target witness.

A MissingInvitee, including a precise selected-user privacy/Premium entry, is
NOT a definite no-creation refusal: creation may already have occurred. Validate
its strict constructor/ID/flags/bounds but return outcome_unknown/retry_safe:false
with a safe partial-creation warning. Never return chat_id success for a group
whose intended initial membership was not confirmed, and never retry or repair
it. Foreign/duplicate/malformed missing-invitee evidence is unknown too.

After valid ACK ALWAYS perform genuinely new raw full self/contact/default-TTL
reads, messages.GetFullChat(new numeric ID) and targeted GetPeerDialogs for that
exact InputPeerChat. Require exact messages.ChatFull/full ChatFull.id, one unique
complete matching ordinary Chat and complete ChatParticipants for that ID, with
exactly two unique rows: ChatParticipantCreator(self) and ordinary
ChatParticipant(chosen,inviter_id=self), strict native dates/rank/version fields.
No forbidden/partial roster, third person, admin/restricted alternative, count
delta, ACK roster or cached full result substitutes. Require creator/live/basic/
unmigrated identity, exact title, empty about and untouched original self/contact
facts/default TTL. Validate current compact photo as ChatPhotoEmpty; optional
ChatFull.chat_photo may be absent or actual PhotoEmpty with a strict signed64 ID.
It is not a file/photo-selection proof. A real present photo is outside this
profile, never removed automatically.

Require the fresh Full and Dialog TTL to match the reviewed period (actual
optional absence may mean0 only under the pinned complete constructor semantics).
Validate complete notification/default-rights/settings observations and supported
received-mask provenance where needed; no guessed rights defaults, false flag
substitution or default-settings write. Compare all counterpart facts shared with
the ACK Chat, except validated dynamic counters/version, which are not incarnation
tokens. The fresh account default TTL must still match. No prior new-group
settings exist to preserve: this verifies observed creation settings, not an
invented preexisting group snapshot. Default invite links may already exist;
apply ADR0060 redaction and discard any returned bearer link, never export/fetch/
render one or demand its absence.

Only ACK plus this required fresh post-state within the Native original lifetime
emits EXACT `{chat_id:canonicalMarkedPeerChatId}`. No extras/optional fields or Empty
are native success. A caller supplied, reconstructed or cached DTO with that ID
does not prove any of these reads or the original sender ownership.

## Honest uncertainty and bounded new-chat ingestion/open

Creation has no request nonce/CAS/idempotency token. Strict rich creation evidence
and fresh exact roster are an RPC acknowledgement plus observed post-state, not
proof of sole causation, exclusive creation interval or durable future membership.
Another session can create an identically titled group or change this group
between observations. A title search/equal roster/later dialog is never a way to
deduplicate, recover its identity or upgrade an unknown receipt. Conservative
ACK checks may produce unknown even when Telegram created a valid group.

Only a genuinely received allowlisted exact-mutation Telegram rejection whose
semantics establishes rejection before creation is a definite refusal (for
this profile the closed allowlist is CHAT_TITLE_EMPTY, INPUT_USER_DEACTIVATED,
TTL_PERIOD_INVALID, USERS_TOO_FEW and USER_RESTRICTED). Generic
translated/local errors, server500/CHAT_ID_GENERATE_FAILED or
CHAT_MEMBER_ADD_FAILED do not establish atomic no-effect and remain unknown once
dispatch was possible. Flood/reconnect/migration/timeout errors never trigger a
retry. INVITE_REQUEST_SENT or any unexpected pending form is unknown. Loss of
ACK, bad/partial evidence, postread failure/drift, ownership/deadline/caller loss
after possible dispatch is outcome_unknown/retry_safe:false, even after valid
ACK. A later successful read cannot relabel that receipt.

The protocol foundation must declare the following OPTIONAL creation-specific
error detail in `schemas/errors.json`, both SDKs and protocol docs, with strict
helper decoders/conformance fixtures. It uses existing open ErrorData extras;
existing error codes/numeric mappings and unrelated error/null policies do not
change. The detail is not a new method, retry permission or self-authenticating
statement supplied by caller JSON:

```text
error.data.group_create EXACT {
  version:1,
  outcome:"not_created",
  basis:"not_dispatched"|"telegram_rejected",
  retry_safe:false
}
```

All four keys are required, extras/duplicate keys/nulls/coercions/unknown versions
are invalid. For this specialized refusal matcher the native JSON-RPC error
object is EXACT `{code,message,data}`, with data EXACT `{code,group_create}`;
message is a bounded safe constant, never rendered as untrusted remote text.
Outer numeric/string codes must agree with the existing table. not_dispatched
permits only INVALID_PARAMS, NOT_SUPPORTED, AUTH_REQUIRED or UNAVAILABLE;
telegram_rejected permits only INVALID_PARAMS or FORBIDDEN. Missing/malformed/
extra detail, conflicting outcome markers, a different code pair, bare existing
error code or translated error text cannot establish no creation. Globally open
error objects remain open; only this narrow positive-evidence matcher is closed.

Native may emit not_dispatched ONLY from the genuine original group.create
RequestContext after an actual terminal rejection that never published a
CreateChat to its original sender, with every admitted native task/read/sender
future fully settled and no possible creation left running. A completed pure
preflight refusal may qualify; unfinished/cancelled/draining work cannot. Native
may emit telegram_rejected ONLY after the original CreateChat sender's exact RPC
result genuinely yields one allowlisted raw Telegram denial above, all actual
native work has fully settled, and no other creation was dispatched. Preserve
that raw-source classification before generic translation; never infer it back
from an SDK error class/message. Missing-invitee, member-add/500/pending errors,
postread failure or loss after possible dispatch emits no positive detail.

Host must recognize this only on an actual error frame correlated by its pending
request entry to THAT tracked group.create wire ID, method, original account,
plugin/connection/run and original capability/handshake. Payload-supplied IDs or
an equal ErrorObject are not correlation. Retain the original request/drain
ownership until genuine response/EOF and actual settlement. The specialized
tracked path may then yield a private nonserialized settled-creation-refusal
variant/evidence to App. A generic HostError::Rpc, a locally constructed Host
error, timeout/caller loss, process/connection drain, bare EOF, deserialized DTO,
malformed/foreign/duplicate response or photo-settled variant cannot mint it.
An error response missing the required provenance remains unknown after attempt
admission, even when its ordinary code is INVALID_PARAMS/FORBIDDEN. Host has no
authority to invent Native's inner sender completion from elapsed time.

App accepts definite refused settlement only from that private original correlated
evidence, while its same attempt/owner and App deadline still permit adoption,
and after ALL actual Native/Host/App sender/read/DB jobs for that attempt really
settle. No pending owned DB adoption may remain. App performs no creation-row
ingestion on this error path. Emit the following exact normalized failure on
BOTH App transports, using a fixed local message and camelCase detail:

```text
{ok:false,error:{code:"unavailable",message:"The group was not created.",
  retrySafe:false,groupCreate:{version:1,outcome:"not_created",
    basis:"not_dispatched"|"telegram_rejected",retrySafe:false}}}
```

The typed/JSON adapters strictly validate the whole specialized error object and
detail before producing an internal settled-refusal classification. UI consumes
that classification for the immutable refused receipt, never arbitrary thrown
objects, code/message matching or generic definite-error helpers. Everything
else after creation-attempt admission uses this exact creation-specific safe
failure, retaining the existing outcomeUnknown/retrySafe semantics and NO
positive groupCreate detail:

```text
{ok:false,error:{code:"unavailable",
  message:"A group may have been created. This action is not retried.",
  outcomeUnknown:true,retrySafe:false}}
```

Its receipt is unknown; actual unfinished work still retains its drain/lane/job
ownership. All creation failures are nonreplayable/nonretryable, including definite
refusal; generic error-code retryability must not schedule this action. Pure App
input validation before attempt admission can return its ordinary input error
without an attempted-creation receipt; it cannot manufacture settled Native
evidence. No late settled detail repairs a receipt already made unknown.

Native confirmation emits no raw Updates, synthetic service message, contact or
optimistic conversation event. Frozen result contains only chat_id. App then
performs ONE canonical targeted chats.get for that ID under the SAME actual
account/storage/run job and remaining original **App** deadline. This read is
separate from Native's internal confirmation; it provides a genuine ordinary Conversation
for the normal local chat path. It must return the exact basic-group ID/kind,
fresh safe reviewed title and coherent supported observations. Do not call the
public App settings reader that requires an existing persisted row or turn the
returned ext into App action contexts. No sync-all/dialog scan is needed.

Under the original binding and real thread coordination, conditionally ingest
that observed Conversation through the existing Core conversation ingestion and
change-bus path, in one transaction that checks the original enabled account
birth/plugin/storage and **absence of that conversation row** immediately before
application. Do not call an unrestricted upsert and overwrite an existing chat.
If a row is already present, or appears through an independent legitimate event,
do not adopt/patch/erase it as this attempt's newly inserted row: local completion
is unknown. No fake success or attempt-id claim is inferred from equal titles.
The transaction records the actual inserted row ID/birth/kind; capture and check
that exact row after ingestion and before open, without recapturing a replacement.
All ordinary path validation/redaction remains active; no bearer links or unsafe
ext/path data bypass it. Publish only the resulting ordinary real ingest change.

App returns an opaque normal Thread plus the receipt Open token for topicId=null
only after native success,
strict targeted read, owned conditional ingestion and same-row/lifetime checks.
Use the existing normal open-thread route; do not fabricate local: IDs, merge
platforms, change an existing selection by title, send a draft or trigger read
receipts as part of confirmation. Navigation after settlement cannot create again.
An open failure after confirmed ingestion is a local navigation failure; retain
the acknowledged creation receipt and offer only Open group for the captured
same live row. Ingestion/read/owner ambiguity before this confirmation is unknown,
not an invitation to repeat creation. Normal independent sync may later discover
a remotely created group, but cannot resolve or attach it to an unknown attempt.

## Closed App DTOs, immutable Choose / Review / Create and receipts

```ts
type GroupCreateCandidate={userId:string;label:string;username:string|null};
type GroupCreateChoices={accountId:string;choiceContext:string|null;items:GroupCreateCandidate[]};
type GroupCreateReview={accountId:string;context:string|null;title:string;userId:string;
  userLabel:string|null;kind:"basicGroup"|null;autoDeleteSeconds:number|null;canCreate:boolean};
readGroupCreateChoices({accountId:string}):Promise<GroupCreateChoices>;
reviewGroupCreate({accountId:string,choiceContext:string,userId:string,title:string}):Promise<GroupCreateReview>;
createGroup({accountId:string,context:string}):Promise<{thread:Thread;openContext:string}>;
openCreatedGroup({accountId:string,openContext:string}):Promise<{thread:Thread}>;
```

Root consumer-seam clarification after the Host/Core boundary review: the fourth
App method is a pure same-row Open check, not another native method or mutation.
Core's CreatedGroupRow cannot cross the wire or be reconstructed from a Thread.
App therefore reserves an independent random opaque openContext with the attempted
receipt before creation; only acknowledged conditional ingestion attaches the
actual original metadata-only CreatedGroupRow and returns that token. Keep it in
the same combined64 receipt entry, not another proof pool. It is not the consumed
choice/review context and cannot authorize creation or repair.

Every creation-receipt Open, including the first successful navigation, calls
openCreatedGroup with that token. Under the original account/storage/run and
account-lane then exact whole-thread coordination, App calls the existing Core
same-row check immediately before returning the original Thread for the normal
navigation route. Never reconstruct/adopt a replacement row from an equal ID or
title. Unknown/refused/evicted receipts, foreign tokens, row/owner replacement or
revocation refuse Open locally. A reconnect cannot recapture a new original
producer for an old receipt. No new native read, write, creation, outbox, receipt
upgrade or replay occurs; Open failure preserves acknowledged creation status.
The token is internal routing data, never a label/log payload or a cold-recovery
promise. This adds no protocol method, API minor or database schema.

All params/results are exact closed required-field objects on both transports,
including required nulls. IDs stay opaque routing data and are never labels.
App owns its choice/review tokens; final submission obtains title/user/kind/TTL
from its immutable original review, not mutable UI fields. Require exact native
preview echo and native result's one canonical marked PeerChat ID. Missing/null/
undefined/object/truthy/extra result shapes, mismatched account/user/title or lost
possible-dispatch results are unknown. Mark createGroup nonreplayable on BOTH
transports. Pure reads cannot silently create or submit anything.

Add an account-scoped entry “New group” / “Новая группа”. It opens the title form
and explicit “Choose contact” / “Выбрать контакт” action, bounded literal contact
list/local name filter and single radio choice. Then “Review group” /
“Проверить группу” performs the pure preview and opens a SECOND immutable review.
Show captured safe account label, exact title, chosen person's fresh label and
“Private group” / “Закрытая группа”; explain that this first profile contains you
and this one person, with no description/photo. Show the observed auto-delete
period as “Off” / “Выключено” or a localized exact duration (fallback exact number
of seconds); it is an observation used for this group, not an account setting
editor. Explain that Telegram privacy may prevent adding the person.

Confirmation is explicitly “Create group” / “Создать группу”; Cancel/Отмена is
safe and initially focused. No submit on opening, choosing, filtering, Enter in
the title field, preview completion, remount or expired-review refresh. Render
all untrusted labels/title/username as literal text, no markup/link activation,
raw IDs/hash/phone/proof/ACK or implementation details. Duplicate human names use
only an observed literal username as secondary information; unresolved identity
ambiguity can be cancelled, never resolved by exposing a raw ID fallback.

Review captures original account/run/self, choice/review/context/revision, exact
title/person/TTL/kind, safe labels and operation. Never replace labels/context
under an open review. Selection/title/account/run/capability/expiry/refresh changes
close it and require a new explicit review. Retain harmless title/person drafts
through remount/filter/A→B→A, but stale/unlisted selections cannot submit. Preserve
existing message/file/contact/group-setting/invite drafts and uncertain receipts.
Use RU/EN keyboard/focus restoration/Escape-before-submit, busy/unavailable reasons,
desktop and375px usable hit areas, long-label wrapping and no clipped controls.

Creation receipts are account-scoped before a Thread exists. Extend the SAME
combined64 safe group action ledger with immutable attempt ID/account label,
reviewed title/person label/creation operation and pending|acknowledged|refused|
unknown plus safe notice; only acknowledged receipts gain an opaque captured
new-thread/row handle for Open. Retain no raw contact payload/hash/phone/token/
native ACK/serialized account observations or bearer link in receipt/log text.
Pending blocks duplicate creation and account-affecting actions until ACTUAL
settlement even if the caller leaves. Unknown survives refresh/remount/reconnect
and is never evicted to make room. Only acknowledged/refused may be evicted.

Acknowledged wording: “Telegram acknowledged creation; a fresh group read confirmed
you and this person.” / “Telegram подтвердил создание; новая проверка группы
подтвердила вас и выбранного участника.” Unknown clearly says a group may have
been created, may be missing the person, and this action is not retried. No
“Retry”, automatic re-create, invitation/description/photo repair or delete is
offered. Another deliberate creation requires the existing separate-new-action
acknowledgement plus fresh choices/review, with a duplicate-group warning; it is
never labelled recovery. Cold restart reconstructs no proof or pending job and
never replays creation; this slice adds no durable attempt journal and promises
no durable receipt recovery after process death or server-side deduplication.

## Focused acceptance after root review

Root accepted this profile, pure API1.9 prerequisite, explicit inherited TTL,
missing-invitee partial-creation uncertainty, sender settlement and conditional
new-row ingestion. Findings create-contract-1/2/3 are closed by the explicit
per-layer deadlines, Native-only hash evidence and exact correlated settled
refusal seam. Review the coherent protocol foundation once before dependent
Native/App/UI consumers. No
production/schema/registry/UI edits or count promotion occur in this document.

Boundary regressions must cover:

* Frozen raw exact keys/duplicate members; kind omitted/null/channel; about
  omitted/null/empty; one/empty/multiple/self/bot/noncontact IDs; strict title
  UTF-16/UTF-8/control/bidi/presence checks and unchanged frozen SDK optional
  semantics. Closed preview schemas, required-null round trips both transports,
  capability/API/method identity negotiation and old1.8 unavailability. Closed
  versioned optional group_create refusal detail, exact numeric/string code
  pairs and raw-error allowlist, actual original response correlation/private
  settled evidence, closed normalized App failures BOTH transports; malformed,
  forged, wrong-method, generic/translated/locally generated/timeout/draining
  errors never become no-creation. Hold actual sender/DB work pending while
  injecting detail; prove refusal cannot settle before those tasks settle.
* Fresh full self versus cached self/input peer, original actual sender/context/
  connection/client/work/account/storage birth; App host self ID versus
  Native-only self/contact UserFull/hash facts with no hash export;
  labels/flags/blocked/privacy evidence; default TTL0 and positive int32 plus
  explicit0 serializer flag, changed default and title drift. No contact import,
  username resolution, file/photo permit authority or invented group Thread.
* Actual ten-family combined64 proof/receipt budget and token collision/pruning;
  every invalidator BOTH directions, creation choice consumption, read failures,
  actual4 shared slots/account lane/native sync_lock, no review-time resource
  leases, independent App/Native original60s before awaits, delayed Native
  admission after earlier App preview, frozen create without a deadline field,
  possible Native dispatch after App expiry but before Native expiry, no late
  adoption/unknown upgrade and no assumed cancellation attestation; caller
  cancellation/stop/deadline drain with
  a genuinely still-running sender and owned DB worker. No replacement-owner
  adoption or capacity release on outer waiter completion.
* Exactly one pinned raw CreateChat, original InputUser/title/explicit TTL, no
  self in users, no helper/retry/DC migration/sleep/own-update cache ingestion.
  Actual generated InvitedUsers and rich Updates/Combined, mandatory unique
  Chat+creation service witness, both permitted creator-vector shapes, exact
  marked-ID peer-class round trip, foreign/duplicate/conflicting/short/empty/
  malformed ACK, all missing-invitee forms and unexpected Channel results.
* Genuine new Full/complete two-person roster/creator/member/inviter/postread,
  untouched original self/contact/default TTL, exact title/empty about/photo/
  supported settings and link redaction. Wrong member/third user/forbidden roster/
  surviving photo/TTL drift cannot confirm. Definite trusted no-creation denials
  versus conservative500/member-add/partial-creation unknown, later equality
  never healing the receipt and no automatic retry/repair/rollback/replay.
* Native result only chat_id; targeted ordinary chats.get under original remaining
  App deadline; exact account/ID/kind/title; owned conditional new-row ingest and
  normal bus/open path. Existing-row collision, independent event insertion,
  account remove/recreate, storage/row replacement, DB error/caller loss and
  open-only failure have distinct honest handling. No unrelated chat/contact/
  member/message/outbox change, no fabricated service message or sync-all scan.
* Exact closed App result decoding on both transports, nonreplayable create,
  immutable account/title/person/TTL review, literal duplicate/long labels,
  pending/refused/unknown retention, A→B→A drafts, separate-new-action warning,
  keyboard/focus/hit areas/geometry and no IDs/links/payload leakage.

Minimal first visual plan: six synthetic captures once — RU desktop form/review,
EN desktop review, RU375 review, EN375 form/review — plus behavior fixtures for
unavailable/default-TTL state, held pending, partial-creation unknown, successful
normal same-row Open and row-collision refusal. Inspect only these changed surfaces and
concrete failures, not every unchanged theme. One combined same-source Actions
Verify gate follows implementation; source readiness is not passing runtime/UI
evidence. No local runtime/import/test/build/cargo/tsc/browser/dependency install,
real-account/group creation, legacy data, VPN/power/display/public push or count
promotion is performed for this contract.
