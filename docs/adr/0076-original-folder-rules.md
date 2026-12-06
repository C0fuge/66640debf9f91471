# ADR0076: original Telegram custom-folder rule editing

Proposal 2026-12-06. Exact base `aaf25f4b98fa0bd10b65e67f7f03e62c13290960`
contains verified ADR0075 source `ca53dfc3fdf00fd5917711d6a991fefc5590c840`,
merge `f31d5112543addab17412c478671dd0da8d61894`, public
`a325f92b110946cb0d2ba11ba7e9aaa80cfeaccb`, Verify47658170073:
App140/nativeTelegram106 of128, API1.14/database-schema16. This contract changes
no implementation, readiness, inventory or version. Root focused contract review
is required before typed, Native, Host, App or UI builders.

## Useful bounded operation and evidence

Let one authenticated human Telegram account explicitly edit the five inclusion
categories and three state exclusions of one existing ordinary custom folder.
Read its original rules, toggle locally, review the changed rules, then Apply
once. Native category names are contacts, non_contacts, groups, broadcasts and
bots; the frozen DTO calls broadcasts `channels`. State exclusions are muted,
read and archived. No explicit peer addition/removal, pin change, rename, icon,
color, folder creation/deletion/order, sharing, chatlist import or MAX support.

The official [folder API](https://core.telegram.org/api/folders),
[filter constructor](https://core.telegram.org/constructor/dialogFilter),
[complete getter](https://core.telegram.org/method/messages.getDialogFilters)
and [upsert](https://core.telegram.org/method/messages.updateDialogFilter)
establish that rules reside in a whole DialogFilter and the setter returns Bool.
The getter and setter are user-only. Omitted filter deletes: this operation must
always provide the complete original target with its unchanged ID. Official pages
currently describe layer225; the locked Telethon1.46.0/layer233 source defines
the actual wire pin:

```text
dialogFilter#aa472651 flags:# contacts:flags.0?true
  non_contacts:flags.1?true groups:flags.2?true broadcasts:flags.3?true
  bots:flags.4?true exclude_muted:flags.11?true exclude_read:flags.12?true
  exclude_archived:flags.13?true title_noanimate:flags.28?true id:int
  title:TextWithEntities emoticon:flags.25?string color:flags.27?int
  pinned_peers:Vector<InputPeer> include_peers:Vector<InputPeer>
  exclude_peers:Vector<InputPeer> = DialogFilter;
messages.dialogFilters#2ad93719 flags:# tags_enabled:flags.0?true
  filters:Vector<DialogFilter> = messages.DialogFilters;
messages.getDialogFilters#efd48c89 = messages.DialogFilters;
messages.updateDialogFilter#1ad4a04a flags:# id:int
  filter:flags.0?DialogFilter = Bool;
```

Fixed first-party Desktop commit `c263e5aaf90b30ae928c9d053296b569165cdc75`
supplements semantics: [rule matching](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_chat_filters.cpp#L339)
checks explicit exclusions first, gives explicit inclusions precedence over
category/state predicates, and treats bots separately from ordinary contact DMs.
[Serialization](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_chat_filters.cpp#L227)
separates pins from include peers. We preserve the original partition instead of
rebuilding it through Desktop's history objects or normalized DTOs.
[Editor validation](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/filters/edit_filter_box.cpp#L1036)
rejects an empty include expression and the category-only main-list equivalent.
These are local supported guards here, not a complete server validation model.
Source copies, URLs, full-file and relevant class/function hashes, locked wheel
SHA256 and extraction equality stay in private source-provenance.json.

Current `folders.py` uses a detached full native definition snapshot, but its
normalized `chat_ids` merges include and pin vectors. `folder_writes.py` supports
only manual targets and reads through ordinary client wrappers; its cached self,
literal Python True and postread are not this new reviewed authority. Do not
borrow its saved view or silently generalize its four setters. ADR0057 remains
the manual-management contract. ADR0047/Core `owned_folders` store definitions
and explicit evidence; App `chat_folders` deliberately reports partial membership.
Its 200-row query prefix, unknown/missing counts, reusable cached context, local
rows and ManualFoldersPanel never authorize these rules or supply a full roster.

## Frozen compatibility and minimal typed addition

Keep the frozen broad method, open FolderRules and Empty semantics:

```text
folders.set_rules({account_id,folder_id,rules:FolderRules}) -> {}
capability:folders.rules; timeout60s
```

Do not globally close FolderRules, change its omitted/default/nullable legacy
members or reinterpret exclude_chat_ids/pinned_chat_ids. Existing folders.list,
manual management and typed default Empty behavior remain compatible. Older
peers need not emit a new ACK. Preserve raw absent/optional-null legacy ACK
compatibility; if a non-null extension is present validate it before generic
Empty projection, including duplicate handling. Reviewed finals require their
exact non-null ACK and cannot succeed with bare `{}`.

Propose API1.15.0, one read-only method and its capability:

```text
folders.preview_rules({account_id,folder_id})
  -> {version:1,can_edit:boolean,folder:EditableFolder|null,
      proof_id:string|null,read_id:int64|null}
EditableFolder={folder_id:Id,title:string,rules:EditableRules,
  reference_counts:ReferenceCounts}
ReferenceCounts={included:integer,pinned:integer,excluded:integer}
EditableRules={include_kinds:["contacts"|"non_contacts"|"groups"|"channels"|"bots"...],
  exclude_muted:boolean,exclude_read:boolean,exclude_archived:boolean}
folders.rules.preview:true
folders.rules:{review_profile:1,fields:["include_kinds","exclude_muted",
  "exclude_read","exclude_archived"]}
```

Every shown preview/result/nested field is required and closed. Canonical kind
order is contacts, non_contacts, groups, channels, bots, with each at most once;
empty is allowed when original explicit include/pin membership remains. Require
literal booleans and exact integer1, exact field array/order, no extras. Capability
objects do not weaken existing boolean capability semantics elsewhere. Require
original negotiated major1/minor>=15, folders+folders.matching, these exact
declarations, active original read/final/raw receive/publication handlers and
genuinely supported App method. Both actual SDK paths must enforce the profile.
Incomplete, forged or older support never selects a permissive generic fallback.

folder_id is a canonical decimal string for signed int32 ID>=2; no numeric/bool
ID, leading zeros, local alias, Inbox/Archive/All, absent/null selector or target
override. Its value is only a selector until the original fresh native read
establishes the exact ordinary target. Preview is per target, with no search,
pagination, hydration or arbitrary renderer-provided native definition/map.
Supported preview has can_edit=true, full EditableFolder and non-null original
proof/read IDs. A fully validated but unsupported target has false and all three
nullable fields null, not an empty rules claim. Missing target is NotFound;
malformed/foreign/incomplete/overbound observations fail rather than become a
safe empty result. No proof arises from an equal cached folder.

reference_counts is required, closed and non-null inside supported EditableFolder;
each member is a strict integer0..4096, never bool, fraction, string or coercion.
It records exactly the original target include_peers, pinned_peers and exclude_peers
vector lengths, respectively, after complete validation. These are reference
vector sizes, not evaluated dynamic membership, remote chat totals or cache counts.
Unsupported preview has folder=null and therefore no counts object. Retain the
counts with the sealed original proof; no extra getter, hydration or cached member
lookup supplies them. The final accepts no counts or reference-fact override.

The reviewed final's original raw params are exactly:

```text
{account_id,folder_id,rules:RuleChanges,review:{proof_id,read_id}}
RuleChanges={include_kinds?:[supported kinds...],exclude_muted?:boolean,
  exclude_read?:boolean,exclude_archived?:boolean}
ACK={folder_rules:{version:1,proof_id,read_id}}
```

All outer/review/ACK fields required and closed; RuleChanges has1..4 allowed
members, no null/default insertion, and every supplied member must differ from
the original. include_kinds is a changed complete canonical category set, not an
append/remove command. Unmentioned fields preserve the original. Reject no-op,
extras, unknown kinds, duplicates, coercion and explicit pin/exclusion vectors.
Native and Host independently compare original vs proposed changes. Host supplies
review tuple from sealed authority. proof_id is a per-run unique opaque64-lowercase-
hex token; read_id the exact original published positive signed64 RPC ID. No
latest-by-account lookup, token reuse, nonwrapping sequence reset or reconstruction
from an equal DTO. Consume synchronously before sibling invalidation/await and
retain the consumed proof plus exact changes in the original actual attempt.
The ACK binds that consumed tuple and exact original final; it is not authority
created by rendering a DTO or reconstructing Empty. Raw SDK validation runs before
typed decoding/default projection, protects duplicate ancestors and required null,
and cannot let omission of nullable fields masquerade as literal null.

## Original complete snapshot and supported preservation

Capture the actual original enabled AccountRow/birth/plugin, storage observation,
human self, run/client/connection/handshake, methods/caps/manifest and generation.
Native retains actual SDK Account/params/data, RequestContext/raw RPC ID, sync
lock, sender and original receive interval. An equal account/self/definition after
remove/re-add, reconnect, stop/start or capability A-B-A is a different owner.

Under the existing actual account settings lane and sync_lock, do a purpose-owned
fresh `users.GetUsersRequest([InputUserSelf()])` and one GetDialogFiltersRequest.
Self must be the original full nondeleted/nonmin/nonbot/nonsupport human with
positive int64 ID, nonzero access hash and genuine self identity. Never cached
get_me, get_input_entity, username/hash-zero discovery, resolve fallback, iterator,
partial scan or ordinary client convenience request. No peer/entity hydration is
needed: InputPeer references come from the complete original definitions.

Validate the entire genuine layer233 messages.DialogFilters envelope, all native
constructors/fields/vectors/title entities and tags/order before selecting target.
Pin original scalar ranges/flags, CIDs/registry, serializers/readers/functions and
raw receive path. Generated readers can discard unknown flags and vector markers:
require exact lossless original-body validation and bounded vectors before
allocation/projection; object reserialization alone is insufficient without those
bounds. Preserve all known unedited facts, including title_noanimate and tags.
Unknown flag/constructor/field semantics, malformed suffix/trailing/duplicate data
or unsafe title formatting refuses the complete authority, never silently drops it.

Target must be exact DialogFilter, ID>=2, custom/telegram, known not shared.
DialogFilterDefault, IDs0/1, DialogFilterChatlist regardless of has_my_invites,
shared/unknown-sharing, UI-local/generic/cross-platform folders and unknown special
constructors cannot be edited. Known protected siblings may remain in the full
validated snapshot and are preserved exactly; never omit them from comparison.
Target title must be nonempty safe literal text with the existing supported
empty/custom-emoji-only entities; spoilers/other formatting refuse. Known bounded
color/icon/title animation and native peer hashes are preserved, not re-created.
References support only exact InputPeerSelf/User/Chat/Channel with valid scalar
IDs/hashes and original current self. Topic, InputPeerEmpty/from-message/unknown
references refuse; no guessed semantics or cached replacement. This operation
does not claim that a referenced channel is an ordinary group or evaluate its
current membership; the original unchanged reference remains opaque server input.

As a deliberately narrow target subset, reject duplicates within a peer vector
and overlap between include, pin and exclude sets after canonical self identity.
This does not declare all overlapping Telegram filters invalid; it avoids
normalizing a form the current manual editor also refuses. Never remove overlap
to make it editable. Reject original or proposed empty include expression (no
category and no explicit include/pin), and category-only main-list equivalent:
all five categories, exclude_archived=true, other two exclusions=false, with no
include/pin/exclude references. These checks are independent of title animation.
Native uses the exact original vectors; Host, App and UI independently apply the
same local guards from the original sealed/projected counts: an empty include
expression has no categories and included+pinned=0; the main-list equivalent has
the stated flags and included=pinned=excluded=0. An excluded reference prevents
the latter equivalence but does not make an otherwise empty include expression
valid. Explicit include/pin references permit empty categories. Never derive any
guard from partial cached membership or accept renderer-submitted count facts.
Other supported category/state combinations may toggle both on and off.

Keep existing local bounds:128 definitions,4096 peers per vector,16384 aggregate
references and1MiB complete native body; title<=4KiB, entity count<=1024,
emoticon<=256B with valid Unicode/ranges. Use the existing bounded pinned self
validator. Complete preview/App result<=128KiB and reviewed framed JSON<=132KiB.
These are local support limits, not server quotas. Never truncate a definition,
prefix a vector, drop an unavailable peer or guess a replacement to fit.
Store immutable detached original native values plus complete canonical native
bytes/fingerprint and target identity; no mutable received TL objects as truth.

At final, under the same actual owner/lock/original deadline, repeat fresh self
and complete GetDialogFilters. Require original self/classification/input hash
and byte-exact full definition vector, all title/entities/flags/references/hashes,
tags and order. Any target or unrelated-definition drift refuses before dispatch.
Do not adopt a newer matching target, silently refresh, reissue proof or extend
expiry. No app-config quota fetch is needed: definition and explicit reference
counts never grow. Server eligibility/validation still applies.

Construct a detached exact copy of the original target and change only requested
category/state bits. Assert all nonchanged fields and every ordered native peer
reference byte equal; target.id and request.id equal original. Submit exactly one
purpose-owned raw UpdateDialogFilterRequest(id=original_id,filter=complete_target),
filter flag present. No deletion, order setter, pin/archive operation, peer-folder
move, resolve, raw update ingestion, hidden postread or compensating write.
Success is the original server ACK; explicit later read shows current rules.
There is no server CAS: another client can alter rules or peers after preflight,
and the full upsert may overwrite those concurrent changes. Exact preservation
applies to our submitted original snapshot, not an atomic server guarantee. No
repair, automatic refresh/reapply, rollback, replay or second mutation follows.

## Actual ownership, raw ACK and nonreplayable result

Use a distinct folder-rules purpose holder over accepted raw_transport mechanics.
Do not enter pinned_order/clear/photo/create/leave purpose, forge their flags or
replace their guards. Extend exact owner selection and body validation for the
new holder while preserving the original photo→clear writer bridge identity.
Reuse the genuine raw BoolTrue mechanism now present for pinned_order: original
MTProtoSender request/req_msg_id correlation, original TLRequest.read_result and
BinaryReader path, complete body exactly `b5 75 72 99`, decoded literal True,
with original receive marker retained through Python singleton decoding. A local
Future, truthy1, BoolFalse, trailing/foreign result, swapped decoder, matching
later getter/update or generic Empty is not this request's ACK.

Pin no-retry/no-reconnect/flood-sleep and original unmarked-future drain rules.
Local validation and preflight read failures before mutation publication may
refuse. After possible native mutation publication, every false/error/loss/malformed
result, including a genuine correlated RPC error, remains unknown/retry_safe:false.
A genuine received error may release actual owned drain; it supplies no ACK,
no healing and no certificate that the server made no change. No error-class
allowlist, remote no-effect inference, refusal extension or new status is added.
Cancellation, SDK exception, EOF and later matching rules likewise cannot prove
no effect or acknowledgement.

Use the actual shared Native settings one-account/four-global nonwaiting jobs and
App chat_flags combined64 proof/receipt/watch budget, including provisional reads,
as one new family after the current15. No new folder-rules pool, queued admission,
live/pending/unknown eviction or restart restoration. Existing folder-read/manual
lanes must synchronously revoke this authority at admission and coordinate the
same actual sync_lock; the new feature never borrows their separate cached proof
registry. Bridge the existing App native-folder management lane so its read/write
admissions and this preview/final cannot publish stale authority into each other.
Check all shared-family inventory/count assertions together when adding a family.

This is account definition metadata work. Retain the original account storage/root
owner and actual account lane; no selected-chat substitution, roster lock set or
new SendFence domain. Existing per-thread locks/send fences retain their own
meaning. Human wait keeps only detached metadata, no root lease/worker/DB/network
lock/FD. Actual queued/partial/flush writer, reader and native sender work retains
its original shared permit/account lane/root through owned settlement, including
after response transfer, logical stop, timeout or lost caller. Process death needs
writer/reader joins. Preserve account removal veto/refusal/rearm behavior.

Fix monotonic admission before validation/lock/await independently at App, Host
and Native; expire original+60s, Host clamped to original App expiry. Final/status
never renew; no cross-process monotonic timestamp. Autonomous expiry revokes
unused/provisional authority without another request, never pending/unknown receipt
or actual sender ownership. Retain original Work/input terminal claim so stale
watchdog retain cannot cancel a transferred result; genuine external revocation
remains independent. Check current origin/cancel/deadline immediately before
publication, with no intervening await. Host exposes noncloneable purpose-specific
preview/ACK authority; generic calls cannot synthesize it from DTO/Empty or send
a reviewed final on an advertising peer. Preserve synchronized real first-positive-
write bookkeeping, original reader correlation and prewrite/Pending refusal;
never mark published before real bytes or hold publication mutex across await.

Before decoding/failed validation/capability or lock waits, every external
same-account authority-producing read/write invalidates provisional/issued proofs
and future publication: new preview/final, folders.list/manual writes/refresh,
existing pin/archive/settings/group/own-profile/contact/leave work and their raw,
direct/internal, Host generic and both App transports. Scan all raw account
candidates/method ancestors before map collapse; ambiguous scope fences affected
authorities conservatively. Extend sibling notices in both directions once per
actual RequestAdmission/account. Internal preflight creates no external proof.
Keep retained status and exact unused-token discard pure, including original
classification/scope on socket queue rejection. Do not rediscover scope through
broad substrings, or turn a rejected status/late discard into new admission.

## Four App operations and explicit UI

Both socket and Tauri core_request expose these closed operations:

```text
reviewFolderRules({accountId,folderId})
  -> {accountId,accountLabel,folderId,folderTitle:string|null,
      rules:AppRules|null,referenceCounts:ReferenceCounts|null,
      context:string|null,canEdit:boolean}
discardFolderRules({accountId,context}) -> null
setChatFolderRules({accountId,context,changes:AppRuleChanges})
  -> {accountId,attempt,status}
folderRulesStatus({attempt}) -> {accountId,attempt,status}
AppRules={includeKinds:[supported kinds...],excludeMuted:boolean,
  excludeRead:boolean,excludeArchived:boolean}
AppRuleChanges={includeKinds?:[supported kinds...],excludeMuted?:boolean,
  excludeRead?:boolean,excludeArchived?:boolean}
```

Every shown outer field required; nested changes is closed1..4 changed members
using the same canonical categories and strict semantics as Native. Unsupported
review has canEdit=false and folderTitle/rules/referenceCounts/context=null;
supported review requires the complete non-null strict ReferenceCounts object
from the original native target, retained with its sealed context. Missing counts,
null on a supported view or non-null on an unsupported view refuse. The three
required count members use the same names/ranges as Native; they remain read-only
facts for the independent local expression guards, not membership totals.
Selectors do not authorize a target. App binds it from sealed fresh native preview,
requires its returned folder ID match the requested supported selector, and retains that
original identity internally. Final accepts no renderer count/target override, peer map,
native proof/ID/hash, cache roster or arbitrary field path. Context/attempt are
opaque per-original identities; no reconstruction from an equal title/rules.
No local ConversationRow is needed or created to authorize this metadata action.

Reserve safe receipt and consume exact review synchronously before awaits/final
admission. Status is exactly pending|acknowledged|unknown. Retain original account,
safe folder title, before/proposed rules and attempt in client-wide state across
remount, account A-B-A, locale/filter/transport change and lost final response.
Status is pure lookup, no RPC/refetch/renewal/retry. Discard synchronously removes
only exact unused account-matching context; missing/already discarded returns
null, malformed fields fail. Late old discard cannot revoke a newer review,
change a consumed receipt, cancel work or emit an admission invalidation.
Native errors/raw peer IDs/hashes/proofs/paths stay out of renderer/DB/log labels.

Add a narrow App-only folderRulesInvalidated notice, once per actual original
RequestAdmission/account; preserve original admission allowance until its delayed
own notice is consumed, including notice-after-reply. A second external admission
still fences held reads. Ready subscription precedes explicit Read; reset/lag,
account/run/support loss drops authority. Do not clear unrelated threads/composers,
viewers/drafts/outbox. Existing manual fresh-view invalidation remains effective.

Place **Edit Telegram folder rules** / **Изменить правила папки Telegram** in the
existing account-folder controls. Only original Native custom/telegram known-not-
shared ID>=2 entries are candidates; cached candidate selection merely enables
explicit fresh Read, never Apply. Local Inbox fallback, Archive and shared/chatlist
entries have no editor. Dynamic ordinary folders become candidates for this
separate rules editor; they do not become manual member/rename/delete targets.

Read explicitly opens fresh original rule values and safe original account/folder
labels. Eight labelled keyboard-accessible toggles change only a local draft;
five categories serialize to the canonical includeKinds set. No automatic
mount/focus/locale read, implicit refresh or write. **Review rule changes** freezes
the exact original account/folder and proposed rules; show only changed categories
and state exclusions as before→after, with **Apply these rules** /
**Применить эти правила** and Cancel. Cancel initial focus, safe Escape and focus
return; no Enter/default-action shortcut. No-op disables Review/Apply. Reject
locally unsupported proposed empty/default-equivalent expressions explicitly,
using only the original read-only referenceCounts with the immutable draft rules.

Explain that explicit included/excluded/pinned chats stay as observed, and Telegram
evaluates dynamic membership. Existing App cached folder membership remains
partial: it cannot infer all category/contact/mute/read/archive truth, nor show a
remote total. No member preview/count promise and no local matching overhaul.
Other clients can change the definition during an action. Pending disables another
final; unknown remains nonretryable with separate manual Check attempt. Success
says **Telegram acknowledged these rules**, not that local folder contents are
current. No optimistic rule/definition/member/pin/rank writes, DB migration or
automatic postread. Existing guarded explicit folder refresh can update the cache
later; it never heals unknown receipts or replays their draft. Preserve native
folder order, platform-separated chats, left bubbles and accent-only colors.

## Builder sequence and meaningful acceptance

Root contract review first. Then typed protocol/SDK profile and focused review,
Native/Host boundaries, independent runtime-boundary review, App/UI and focused
consumer review, concrete closures, coherent changed-source Actions, and first
changed EN/RU desktop/375 visible control/review/status crops. This ADR alone
authorizes none of those implementation steps or cloud actions.

Required cases: frozen open/default/optional-null Empty compatibility; strict
preview/cap/final/ACK shapes, required null and raw duplicate ancestors in actual
Python Plugin/Connection and Rust handlers; all eight on/off bits and channels→
broadcasts mapping; changed-only rejection/no-op/mixed same-and-changed keys;
complete originals with Default/chatlist siblings and exact title/entities/icon/
color/title_noanimate/tags/order/reference partition/hash preservation.
Check strict original reference counts against each full target vector, all three
required members and0/4096 boundaries; reject bool/fraction/string/negative/overbound,
missing/null supported counts, non-null unsupported counts and forged final count
overrides. Cover empty categories with include/pin refs vs none; all-five+only-
exclude_archived with no refs vs explicit exclusion refs; excluded-only refs do
not rescue an empty include expression. Host/App/UI use original counts even
when cached member rows are empty, stale or partial; no extra native read occurs.

Cover real Self and known peer reference forms without entity hydration; unsupported
target/alias/overlap/special reference/title/flag/unknown constructor and bounded
suffix refusal, no partial authority; empty/default-equivalent guards; original
target and unrelated sibling/order/self/hash/support drift; one baseline success
with fresh self/full getter preflight and exactly one original ID/filter-present
UpdateDialogFilter; zero resolve/delete/order/pin/archive/postread/cache writes.

Prove original raw4-byte True vs false/trailing/forged/foreign/matching-later ACK;
local prepublication validation/preflight refusal vs unknown for every error after
possible mutation publication, including genuine RPC error and locally raised
exception. Genuine received error permits actual drain without ACK or healing;
unmarked work retains its original drain obligation.
Hold real writer queue/Pending/partial/flush, caller loss/EOF/stop, expiry/stale
terminal watchdog; retain actual original root removal veto after result transfer
until owned release. Check shared4/combined64 capacity with all families and no
eviction, all raw/direct sibling admissions, legacy folder read/write interference,
both transports, delayed own notice vs second external invalidation, pure status
and exact late discard including rejected socket queue original classification.
Browser cases cover fresh read/toggle/changed review/Apply, no hidden read/replay,
safe focus/Escape, immutable labels and stable unknown after lost response and
account A-B-A. Full CI retains actual NativeSDKHost and ProfilePhoto WebKit required
markers and both executables. No runtime, test, build, dependency or account action
was performed in preparing this source-only contract.

Candidate arithmetic only: one new preview and the missing setter would yield
native108/129 (21 pending); four App operations would yield App144; proposed
API1.15/schema16. Keep verified App140/native106/128/API1.14/schema16 until coherent
implementation/review/cloud/visual evidence completes. No real-account effects,
whole-app readiness, legacy replacement/deletion or import completion is claimed.
