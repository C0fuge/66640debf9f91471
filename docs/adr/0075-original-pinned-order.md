# ADR0075: explicit original-account Telegram pinned-chat order

Proposal 2026-12-06. Baseline `451f4e7` contains verified ADR0074 merge
`8e9014907c93acfaab826420af42b62638d7fd40`, source `0f89a5e`, public
`11e6720`, Verify47566767202: App136/nativeTelegram104 of127, API1.13,
database-schema16. This ADR alone changes no implementation, version, inventory
or readiness. Root focused contract review is required before builders.

## Useful bounded operation and primary evidence

Let one authenticated human Telegram account explicitly reorder its **complete
existing main-list pinned chats**. A fresh original roster supplies every item;
the user can move those items and confirm a changed permutation. This does not
pin/unpin chats, archive/unarchive, reorder custom folders, change custom-folder
pins, reorder pinned messages/forum topics/Saved Messages subdialogs, or change
another account/platform. MAX remains unsupported.

Only Telegram peer folder0 (main list) is supported. Archive peer folder1,
DialogFolder/Community entries and custom/shared/dynamic DialogFilter IDs are
unavailable. The official [peer-folder distinction](https://core.telegram.org/api/folders#peer-folders)
identifies0 as the default list and1 as Archive; custom folders instead hold
their own `pinned_peers`. Existing `folders.list` projections, cached folder
members/pins and single-chat `chats.get` pin flags cannot establish a complete
main-list order. No current native method supplies that complete original roster.

Pinned Telethon1.46.0/layer233 source, identified by `plugins/telegram/uv.lock`,
contains these exact TL operations and receive constructors:

```text
messages.getPinnedDialogs#d6b94df2 folder_id:int -> messages.PeerDialogs
messages.reorderPinnedDialogs#3b1adf37 flags:# force:flags.0?true
  folder_id:int order:Vector<InputDialogPeer> -> Bool
messages.peerDialogs#3371c354 dialogs:Vector<Dialog> messages:Vector<Message>
  chats:Vector<Chat> users:Vector<User> state:updates.State
inputDialogPeer#fcaafeb7 peer:InputPeer
```

The official [getter](https://core.telegram.org/method/messages.getPinnedDialogs)
and [reorder method](https://core.telegram.org/method/messages.reorderPinnedDialogs)
are user-only. Crucially, setting force unpins server-side dialogs omitted from
the order. This slice always leaves that flag absent, sends only a complete
permutation and never offers force or an omission-based unpin operation.
The generated serializer emits flag0 for `force=False`/None; no truthy coercion.
Its asynchronous `resolve` calls client resolution and therefore must not run:
construct exact InputDialogPeer objects and use the purpose-owned raw sender.

First-party Desktop supplement, fixed commit
`c263e5aaf90b30ae928c9d053296b569165cdc75`, confirms order orientation:
[getter ingestion](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/apiwrap.cpp#L1171),
[dialog application](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_session.cpp#L2846),
[pinned insertion](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/dialogs/dialogs_pinned_list.cpp#L40)
and [saving](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/apiwrap.cpp#L446)
preserve the vector order. Use the existing frozen top-first convention without
sorting or reversal. Desktop's force=true and its newer response topics member
are not adopted. Current official pages report layer225; they support semantics,
while the locked layer233 constructors define the exact wire pin. Private source
copies, full-file/function hashes and wheel equality are in source-provenance.json.

## Frozen compatibility and minimal typed addition

Keep the broad frozen method and its open-object/optional-null behavior:

```text
chats.reorder_pinned({account_id,chat_ids:[Id...],folder_id?:Id|null}) -> {}
capability:chat.reorder_pinned; existing default timeout60s
```

Do not globally reinterpret omitted/null/string folder IDs, constrain old arrays,
require ACK extensions on legacy calls, or change Empty serialization. Preserve
unreviewed typed-default/raw absent/optional-null ACK compatibility in both SDKs;
validate any non-null optional ACK with original duplicate protection. Reviewed
requests always require their exact non-null ACK and cannot accept bare `{}`.

Propose API1.14.0 and one new read-only method:

```text
chats.preview_pinned_order({account_id,folder_id:null})
  -> {version:1,can_reorder:boolean,items:[PinnedItem...],proof_id:string|null,
      read_id:int64|null}
PinnedItem={chat_id:Id,label:string,kind:"user"|"bot"|"savedMessages"|
  "basicGroup"|"supergroup"|"broadcast"}
```

Preview params/result/items are closed with every shown field required. Exact
literal null is the reviewed profile's main-list selector; omitted,0,"0",1,
custom IDs, bool, aliases/extras/duplicates refuse before work/publication.
This is a new profile rule, not a global reinterpretation of the broad setter.
can_reorder=true requires a complete2..64 item roster and concrete original proof
and read ID. False has items=[] and both nullable members null; it means no
supported actionable review, not that the account has no pinned chats. Empty,
single-item, unsupported or overbound original lists never yield a partial proof.
Malformed/foreign reads fail rather than becoming a safe empty roster.

Require original initialize API major1/minor>=14, literal
`chat.reorder_pinned.preview:true`, and the exact closed object:

```text
chat.reorder_pinned:{review_profile:1,folder:"inbox",force:false}
```

Strict integer1/literal false, no extras; preserve existing boolean capability
support elsewhere. Both original registered preview/setter handlers and their
raw validation/receive/publication seams must be active before advertising.
Capability alone is never permission. Older negotiation and incomplete/forged
support cannot enable this slice or a permissive generic fallback.

The reviewed final's original raw params are exactly:

```text
{account_id,chat_ids:[Id...],folder_id:null,review:{proof_id,read_id}}
```

All fields required/closed. chat_ids is a unique changed permutation of exactly
the original roster,2..64 canonical marked peer IDs, top first. No addition,
omission, no-op, duplicate, boolean/number ID, alias, force, topic, target override
or replacement scope. Host supplies the review tuple from sealed original
authority, never renderer fields. proof_id is a per-run unique opaque64-lowercase-
hex token; read_id is that exact original published positive signed64 RPC ID.
No token reuse, nonwrapping sequence reset, account-based latest lookup or proof
reconstruction from equal items. Consume before sibling invalidation/await and
retain the consumed proof plus exact submitted order in the same actual attempt.

Only the correlated original final can return the exact closed profile ACK:
`{pinned_order:{version:1,proof_id,read_id}}`. Nested/outer members are required;
the exact consumed tuple plus the retained original final binds its order. SDK
raw validation precedes generic Empty/DTO projection. No renderer DTO, arbitrary
Bool, reconstructed Empty or later matching order creates authority.

## Complete original observation and preflight

Capture the actual original enabled AccountRow/birth/plugin, storage observation,
human self, run/client/connection/handshake, methods/caps/manifest and generation.
Native retains actual SDK Account/params/data, RequestContext/raw RPC ID, sync
lock, sender and original receive interval. An equal account/self/list after
remove/re-add, reconnect, stop/start or capability A-B-A is not the same owner.

Under the existing actual account settings lane/sync lock, do one purpose-owned
fresh complete self read and `GetPinnedDialogsRequest(folder_id=0)`. Self must be
the original full nondeleted/nonmin/nonbot/nonsupport human with positive int64
ID and nonzero access hash. Never cached get_me, iter_dialogs, GetDialogs prefix,
get_input_entity, username/hash-zero discovery, exported sender or convenience
wrapper. This purpose does not call folder setters or ordinary chat getters.

Accept only a genuine complete bounded layer233 messages.PeerDialogs envelope:
every selected entry exact Dialog, pinned=true, folder_id absent/None or strict
integer0, unique canonical peer; no DialogFolder/Community/unknown variant.
Preserve response order. Each peer must have exactly one coherent full entity
in that same response, never a cached equal one or a second guessed entity.
Full User permits ordinary human/bot DMs; excludes deleted/min/support/service
forms. Saved Messages is only the exact freshly authenticated self. Basic Chat
must be active, not left/deactivated/migrated/forbidden. Full Channel must be
nonmin/not left, with nonzero hash and exactly one ordinary megagroup/broadcast
kind; exclude forum/gigagroup/monoforum/community and unsupported special forms.
Creator/admin flags do not prohibit merely ordering one's own dialog list.

Build each order entry as exact InputDialogPeer(peer), where peer is exactly
InputPeerUser(id,hash), InputPeerSelf for that original self, InputPeerChat(id),
or InputPeerChannel(id,hash), from these original observations. Never send a bare
InputPeer as an order entry. No arbitrary caller InputPeer, InputDialogPeerFolder/Community,
foreign peer or topic/subdialog input. Raw scalar type/range, used flags,
constructor aliases/CIDs/registry/functions/code and serializer/reader identity
are pinned. Complete auxiliary messages/users/chats/state must pass bounded
lossless validation before selecting peers. Unrelated auxiliary entities are not
roster members. Reuse accepted finite receive machinery including genuine
patched Message/MessageService detached fields and installed rights-reader
hooks; never compare a received custom message to generated-only fields or
replace a decoder to make fixtures pass. Unknown/trailing/duplicate/contradictory
data refuses authority. No original read data is ingested as chat/history updates.

Local bounds:64 roster items,256 messages/chats/users each,1MiB raw envelope,
32KiB each safe Unicode label and128KiB complete native/App review result,
132KiB framed reviewed JSON. These are local supported bounds, not Telegram
quotas. Bound full vectors/strings before projection; never truncate, silently
drop an unsupported item or synthesize a replacement peer to fit. Retain only
detached original self/ordered peer ID/input hash/kind/safe label/classification
facts needed for the action; do not retain mutable TL entities as truth.

At final, under the same actual owner/lock/deadline, repeat fresh self and the
complete original GetPinnedDialogs(0) observation. Require exactly the original
ordered roster, labels, identities, kind/classification, input hashes, pin/folder
and self. New messages/unread counts/pts/drafts/notify values are not order intent
and need not equal their old values, but every new envelope remains valid. Any
roster/order/title/hash/kind/self/run/support drift refuses before dispatch;
never adopt that new observation, rerun preview internally or extend expiry.

Only then submit exactly one raw
`ReorderPinnedDialogsRequest(folder_id=0,order=original_inputs_in_submitted_order,
force=False)` with force bit absent. No ToggleDialogPin, archive, UpdateDialogFilter,
UpdateDialogFiltersOrder, SavedDialogs/forum operation, continuation or fallback.
No server compare-and-swap exists: another client can change pins/order after
preflight. Absent force prevents this command from intentionally unpinning omitted
server dialogs; it does not reserve the list or guarantee all concurrent order
changes survive. Do not repair/reapply or unpin unexpected concurrent additions.

## Actual ownership, expiry and acknowledgement

Use a distinct pinned-order purpose holder over accepted raw_transport mechanics;
do not enter another feature's purpose or alter established writer bridge identity.
Pin MTProtoSender send/receive, request serialization, TLRequest.read_result and
BinaryReader original bool/object path. The sole ACK is genuine original
RPC_result for this exact submitted request/req_msg_id whose complete body is
exactly the4-byte boolTrue constructor `0x997275b5`, decoded to literal True with
no trailing data. BoolFalse, truthy1, a locally completed Future, swapped decoder,
foreign result, matching UpdatePinnedDialogs or later getter is not an ACK.
The raw original receive marker must survive decoding to a Python singleton.
Keep no-retry/no-reconnect/flood-sleep configuration and original unmarked-future
drain rules. Error/false/malformed/lost result after possible publication is
retained unknown/nonretryable, even when genuine receive permits actual work to
drain. Do not infer no effect from an SDK class or later matching order.

Reuse the Native settings pool and App chat_flags combined64 proof/receipt/watch
ledger as one new family, including provisional reads. Existing nonwaiting one
actual account job and four global jobs remain; no independent four-job pool,
queued acquisition or live/pending/unknown eviction. Audit all shared-family
inventory assertions together when adding the15th family. Human waiting keeps
detached metadata only, no account-root lease/worker/DB/network/thread lock/FD.

This is account-list metadata work, not a multi-thread history/send mutation.
Retain the original account storage/root owner and existing actual account lane;
do not lock an arbitrary selected chat, create a roster-sized lock set or invent
a new SendFence domain. Extend existing synchronous cross-family admissions so
competing pin/archive/settings/leave/user/contact work cannot publish stale
authority. Preserve existing per-thread locks and send fences for their own
operations; reordering does not purge/history-fence sends or fabricate membership.

Fix original monotonic admission before validation/lock/await separately at App,
Host and Native; expire at original+60s, Host clamped to original App expiry.
Final/status never renew. No monotonic timestamp crosses process boundaries.
Autonomous expiry revokes unused metadata and provisional future publication
without another request, never pending/unknown receipt or actual sender ownership.
Original Work/input terminal claim prevents stale watchdog retain from cancelling
a successfully transferred result; genuine external owner/collision revocation
remains independent. Check current origin/cancel/deadline immediately before
publication without an intervening await.

Every external same-account authority-producing read/write, including this
preview/final and existing pin/archive/settings/group/own-profile/contact work,
invalidates original provisional/issued proofs and future publication before
decoding, failed validation/capability or lock waits. Inspect all raw account
candidates/method ancestors before map collapse; ambiguous/unresolved scope
conservatively fences affected authorities. Cover raw SDK, direct/internal,
Host generic and both App transports. Keep established pure retained status
lookups and exact unused-token discards pure; do not rediscover their scope by
a broad Profile substring. Internal preflight issues no new external proof.

Host exposes noncloneable purpose-specific original preview/ACK authority;
generic calls cannot build it from DTO/Empty or send reviewed final on an
advertising peer. Synchronized first-positive-write bookkeeping and original
reader correlation retain prewrite/Pending refusal. Never mark published before
real bytes or hold a publication mutex over Pending/await. Retain exactly the
original permit/account lane/root work in the writer through queue/partial/flush,
reader, Native sender and owned drain even after the response record settles.
Cancellation/timeout/EOF/caller loss/logical stop is not completion. Malformed
frames retain actual work until genuine owned settlement or process death plus
writer/reader joins. Preserve account removal veto/refusal/rearm behavior.

## Four App operations and explicit UI

Add exactly these closed operations to both socket and Tauri core_request:

```text
reviewPinnedOrder({accountId})
  -> {accountId,accountLabel,folder:"inbox",items:[{itemId,label,kind}],
      context:string|null,canReorder:boolean}
discardPinnedOrder({accountId,context}) -> null
reorderPinnedChats({accountId,context,itemIds:[string...]})
  -> {accountId,attempt,status}
pinnedOrderStatus({attempt}) -> {accountId,attempt,status}
```

All shown fields required; status exactly pending|acknowledged|unknown.
itemId/context/attempt are opaque per-original identities, not raw peer IDs,
array indices, labels or proof strings. App retains the original item→native-peer
map; itemIds must be one changed exact full permutation of that same context.
No cached rows/search prefix/folder membership/random renderer array supplies a
roster. A genuine returned peer need not already have a local ConversationRow;
do not create/upsert one just to authorize this account operation. Preserve safe
original labels/kinds in detached review/receipt state, never raw IDs/hashes/proof
or native errors in renderer/DB/logs. Unsupported review has empty items/null
context/false canReorder and makes no zero-pins claim.

Reserve safe receipt and consume exact review synchronously before awaits/final
admission. Later caller/socket/reply/source loss after possible dispatch retains
unknown with no replay. Keep original account/labels/submitted order/attempt in
the client-wide ledger across remount/account A-B-A/locale/filter/transport change.
Status is pure lookup, no RPC/refetch/renewal/retry. Discard synchronously removes
only its exact original unused account-matching token; missing/already discarded
returns null, malformed fields fail. Late old discard cannot revoke a newer
review, mutate a consumed receipt, cancel work or emit an admission invalidation.

Use a narrow App-only `{kind:"pinnedOrderInvalidated",accountId}` observation-loss
notice, once per actual original RequestAdmission/account across all branches.
A second genuine external admission still fences a held read; never ignore all
notices while busy. Own notice may arrive after its reply, so retain the finite
original admission allowance until consumed. Ready subscription precedes explicit
read; reset/lag/owner change drops old authority. Extend existing sibling notices
for affected scopes without clearing unrelated threads/composers/viewers/outbox.

Place **Order Telegram pinned chats** in one original account's existing controls,
labelled **Telegram main list** / **Основной список Telegram**. No cross-account
merged list or selected-thread-derived account substitution. Explicit Read opens
the complete original roster in top-first order. Accessible Up/Down buttons edit
a local permutation draft; no drag-only dependency, add/remove/unpin/force field,
automatic mount/focus/locale read or mutation. With a changed permutation,
**Review order** freezes the exact original account/list and desired full order;
show numbered original and proposed labels and **Apply this order** /
**Применить этот порядок** plus Cancel. Cancel initial focus, Escape safe dismiss
and focus return; no Enter/default-action shortcut. No-op disables review/apply.

Explain that only existing main-list pins are reordered, no chats are unpinned,
archive/custom-folder pins are separate, and another client can change the list.
Pending disables another final; unknown is nonretryable and separately retained
with manual Check attempt. Success says **Telegram acknowledged this order**,
not that the cached main list has been updated or no concurrent change exists.
No optimistic pin/rank/folder/cache update, DB migration or automatic postread.
Ordinary cached chat-list sorting remains its established behavior; this editor
is the explicitly fresh order observation. A separate explicit new read can
show current order but cannot heal an old unknown receipt or reapply its draft.
Preserve platform-separated threads, left-aligned bubbles and accent-only colors.

## Builder sequence and acceptance

Root contract review, then typed protocol/SDK seam and focused review before
Native/Host builders; one independent runtime-boundary review before App/UI;
one focused consumer review, concrete closures, coherent changed-source Actions
and first changed EN/RU desktop/375 visual inspection. No local heavy verification.

Required meaningful cases: frozen optional/null/default-empty ACK compatibility
and raw duplicate handling in actual Python Plugin/Connection and Rust handlers;
strict preview/capability/final/ACK shapes and real IDs; complete mixed ordinary
roster, self/bot, all supported peer types, known patched-message/right hooks;
unsupported folder/community/forum/migration/foreign/duplicate/missing-hash and
overbound/trailing/unknown-flag refusal; no partial actionable roster; exact
changed permutation, no omission/duplicate/foreign item/no-op; preflight order,
pin/folder/hash/title/self/support drift and genuine fresh baseline success.

Prove one original ReorderPinnedDialogs(folder0,force flag absent) with exact
original InputDialogPeer vector/top-first orientation; zero pin/archive/folder/
resolve/forum/saved/history calls; raw4-byte BoolTrue vs false/trailing/forged/
foreign/later matching evidence; original unmarked send failure and actual drain.
Hold real writer publication/Pending/partial/flush, caller loss/EOF/stop, expiry
and stale terminal watchdog; retain actual original root removal veto after
result transfer until real owner release. Cover shared4/64 capacity without live
eviction, all raw/direct sibling admissions and exact pure status/late discard,
both App transports, stable receipt after lost final response and account A-B-A.
Browser cases cover complete move/review/apply order, no hidden read, no no-op,
safe focus/Escape, own delayed notice vs second external invalidation, labels and
receipts; inspect only changed desktop/375 EN/RU surfaces once. Full CI retains
both mandatory NativeSDKHost/ProfilePhoto WebKit markers and both executables.

Candidate arithmetic only: one new preview plus the previously missing setter
would yield native106/128 (22 pending), App140, API1.14/schema16. Keep verified
App136/native104/127/API1.13/schema16 until implementation/reviews/cloud/visual
evidence complete. No real-account or whole-application readiness follows.
