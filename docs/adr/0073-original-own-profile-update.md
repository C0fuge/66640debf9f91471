# ADR0073: reviewed original-account own name and bio update

Accepted 2026-12-04 after focused root contract review, including the separate
complete-own edit-fields projection described below. Implementation remains
unverified until protocol/runtime/consumer reviews and combined cloud verification.
Baseline `bb4256629e4725270ca59222877ae391518211b7` promotes ADR0072 after
Verify47410604416: App127/nativeTelegram102 of127, API1.11/database-schema16.
This accepted design changes no implementation, protocol version, inventory or readiness by itself.
The owner's continuous rebuild instruction supersedes the older application-work
pause. It authorizes no real-account action, local app/SDK execution, dependency
work, push/CI launch, session migration or power/VPN/display change.

## Bounded result

In **My profile**, explicitly read the original account's own name and bio,
choose changes, inspect an immutable before/after review and submit once.
Support first name, last name and bio only. First name can be preserved or set;
last name and bio can also be explicitly cleared. One raw Telegram request may
carry the selected changes together. No automatic save, field-by-field sequence,
username/phone/birthday/business/emoji/profile-photo edit, suggested contact
photo, file access, server rollback, undo, retry or cross-account bulk operation.
MAX remains unsupported for this method.

An acknowledged receipt means one original mutation received the required User
ACK and the requested supported fields were then observed in a genuine full
self read. It does not prove sole causation, perpetual state, absence of another
client, server CAS or lost-update protection. A later explicit read can authorize
a deliberately new action; it cannot resolve or retry an older unknown attempt.

## Frozen seam and necessary minimal amendment

Keep the broad method and all old optional/null meanings:

```text
profile.update({account_id,first_name?,last_name?,bio?,username?,photo_path?,remove_photo?})
  -> {profile:Profile}
core_to_plugin; capability profile.edit; timeout_seconds=600; progress=true
profile.get({account_id}) -> {profile:Profile}; capability profile
```

The current schema is open, but generated `Option<String>`/`str | None` loses
absent-versus-null presence. Its ProfileResult contains no original read or final
ACK identity. A matching profile or capability boolean cannot prove this reviewed
mutation. Reusing the photo read's settlement record would establish neither
mutation acknowledgement nor a never-applied refusal. Therefore propose additive
**API1.12.0**, with one method-specific reviewed profile on the existing methods.
No new native method, generic error taxonomy or database migration is needed.

Require the actual original initialize request/API major1 minor>=12, registered
profile.get/profile.update handlers and exact capability object:

```text
profile.edit:{review_profile:1,fields:["first_name","last_name","bio"]}
```

Both keys are required, no extras; version is strict integer1, fields are the
exact ordered unique literals. Also require `profile:true`. Old literal true,
missing/false/truthy capabilities and older API peers do not enable this subset;
older broad contract types/defaults remain unchanged. Advertise the object only
with the implemented raw decoder, pins, original owner and final-writer fence.

Extend the successful original own `profile.get` observation using the existing
open Profile.ext, without another preview RPC or hidden getter parameters:

```text
profile.ext.telegram.profile_update = {
  version:1,can_edit:boolean,proof_id:string|null,read_id:int64|null,
  fields:{first_name:string,last_name:string,bio:string}|null
}
```

All five fields required; both nested objects closed. `can_edit:true` requires one
unique native random256-bit lowercase-hex proof_id and the exact positive signed64
JSON-RPC integer read_id of this actual original published read. The profile's
user_id must equal the captured authenticated self. The separate fields object
contains known first_name/last_name/bio from that SAME complete raw self/full
observation: first_name is nonblank; last_name/bio may be known empty. Ordinary
Profile fields retain their existing null/omission serialization on every peer;
do not normalize those DTO fields to issue edit authority. A nonnull ordinary
field must exactly agree with its corresponding edit value. Only a genuinely
complete original observation can supply an empty edit value for an absent TL
optional last_name/about; arbitrary DTO null never suffices. False requires both
proof fields AND fields null. Missing metadata means unsupported.
At proof capacity project a safe ordinary profile with false/null metadata.
A failed/malformed/foreign read never fabricates a false-but-actionable proof.

Only duplicate-free raw `{account_id}` may issue this proof, within the original
successful read. Host checks payload read_id against its actual published wire
ID before serde/default projection, and retains the native tuple privately.
Neither an arbitrary Profile DTO nor another equal-ID read can select it. Native
records retain the original received name/bio facts, including TL optional-field
presence, not merely the projected strings. App issues a separate opaque token;
no native nonce/read ID/hash, raw TL object, ext proof or receipt detail reaches
the renderer, cache, logs or persisted profile/contact DTO.

Reviewed final params contain exactly account_id, review and one or more changed
fields chosen from first_name/last_name/bio:

```text
review:{proof_id,read_id}   # both required, closed, same original tuple
```

Present null for ANY text field is unsupported in this subset, not clear or
preserve. Preserve means the field is absent. Empty last_name or bio means the
explicit clear intent; empty/whitespace-only first_name refuses. Present username,
photo_path or remove_photo, including null/false/empty, is unsupported. Extras,
duplicate members, alias keys, user overrides, coercions and repair/force fields
refuse before network. No global closing/default/null-policy change is proposed.
Typed callers must preserve presence or use this dedicated reviewed decoder.
At least one actual supported textual delta is required; all-preserve/no-op
submissions consume/refuse the review without sending an UpdateProfile request.

Reviewed success is EXACT:

```text
{profile:Profile,profile_update:{version:1,proof_id,read_id}}
```

The closed outer two-key result still contains the genuine newly observed
ProfileResult payload. The closed tuple must equal the consumed original read.
It is not a replacement profile, remote mutation ID, request echo, persisted
receipt or evidence of exclusive causation. The final profile must match the
retained original self and expected supported fields; do not mint a new edit/photo
proof inside this success result. A bare ProfileResult is never reviewed success.

The App read/review uses the independently validated observation fields, never
coalesces ordinary Profile null into empty. Reviewed final success preserves the
genuine ordinary Profile projection; only the purpose-specific comparison treats
complete raw postread absent-or-empty last_name/bio as confirmation of an explicit
clear. Native validates this before emitting the final tuple.

Add feature-specific typed review/observation/ACK decoders in schemas, Rust and
Python SDKs and Host before generic ProfileResult discards unknown members.
Keep legacy ProfileResult/ordinary read serialization unchanged; do not introduce
new null keys into unrelated results. Existing open objects can carry these
additions, but openness alone is not the typed API1.12 contract. Builders must
update the API spec/version/capability types and both SDKs atomically after review.

For definite refusal add only an optional method-specific error-data object:

```text
profile_update:{version:1,proof_id,read_id,
  phase:"before_remote"|"server_refused",retry_safe:false}
```

Closed, required fields and original tuple rules above. This is additive typed
error detail, patterned on existing original mutation details; numeric codes and
standard error decoding stay unchanged. `before_remote` requires drained original
work with no mutation bytes published. `server_refused` requires the exact pinned
request-local raw Telegram error identity for code400 FIRSTNAME_INVALID or
ABOUT_TOO_LONG on this original UpdateProfile, and actual raw-task settlement.
No user-controlled text/error-name substring or generic SDK exception supplies it.
Do not add another allowlist entry without concrete primary evidence and review.
Both phases are nonretryable and consume the proof. All unmarked/lost/malformed
or contradictory possible-write errors remain unknown, including flood/auth/
network/cancel/timeouts. A raw server refusal may release actual work but cannot
clear an earlier distinct attempt's unknown receipt.

## Primary wire evidence and presence semantics

Pinned Telethon1.46.0/layer233 schema and generated source establish:

```text
account.updateProfile#78515775 flags:# first_name:flags.0?string
  last_name:flags.1?string about:flags.2?string = User;
users.getUsers#d91a548 id:Vector<InputUser> = Vector<User>;
users.getFullUser#b60f5918 id:InputUser = users.UserFull;
inputUserSelf#f7c1b13f = InputUser;
users.userFull#3b6d152e full_user:UserFull chats:Vector<Chat> users:Vector<User>;
user#b1b8cc83 ... id:long access_hash:flags.0?long
  first_name:flags.1?string last_name:flags.2?string ... = User;
userFull#b90c2afd ... id:long about:flags.1?string ... = UserFull;
```

The official [profile guide](https://core.telegram.org/api/profile) places names
in User and bio in UserFull. The actual mutation result is the User union,
**not** UserFull or Updates. Therefore its ACK alone cannot confirm bio. The
[method documentation](https://core.telegram.org/method/account.updateProfile)
supports changing the current user's name/bio, and lists the two exact400 errors
above. Username uses a different operation and is outside this slice.

The pinned generated request sets each flag exactly when that argument is not
None/False; an empty string is serialized with its flag set. This source fact
makes omission and explicit empty distinct at the actual wire boundary. The
upstream [Telethon examples](https://docs.telethon.dev/en/stable/examples/users.html)
also specify that omitted fields are preserved. App's tri-state intent is never
passed directly to generic optional-default decoding.

For a genuine complete nonmin original self User/UserFull, absent optional last
name/about is an observed absence, not permission to retain a previously cached
value. The official [User](https://core.telegram.org/type/User) and
[UserFull](https://core.telegram.org/constructor/userFull) replacement rules support
removing omitted fields rather than merging old values. Represent that known
absence as empty text only within the separate profile_update.fields edit
projection; ordinary Profile fields remain unchanged.
Keep its absent-versus-present-empty marker privately for preflight comparison.
Sparse/min/UserEmpty/missing full results and ordinary DTO null remain unknown.
An explicit clear is confirmed only by genuine postread absent-or-empty own
field, never a request echo or absent JSON property. Require first_name present
and nonblank; preserve literal strings without trim/normalization/truncation.

Private `own-profile-update-batch-20261204/source-provenance.json` retains exact
original/saved paths, SHA256 and class line ranges; `primary/` retains six source
files. Pinned api.tl SHA256 is
`c2bbefcaec3285ba46c8af8f429c7012fe5aea253fd16d4be089f91c7c3fa71e`.
Live official pages currently show layer225 and stable Telethon examples1.45;
the pinned233 generated constructors/flags win over differing live User IDs.
The upstream [tag schema](https://codeberg.org/Lonami/Telethon/src/tag/v1.46.0/telethon_generator/data/api.tl)
is the versioned source reference. Sources were read/AST-parsed only; no
Telethon/SDK/app module, dependency, transport or real account was executed.

## Original Native operation and bounded acknowledgement

Use a new own-profile-update purpose, never photo/clear/create/join authority.
Extend the existing exact raw_transport.owner selector mechanically. Capture
original SDK Account/params/data, RequestContext/raw ID/connection, initialize/
manifest/handler/capability identities, known authenticated self, client/sender,
sync_lock, actual connection tasks and request interval before any awaits.
Check the SAME objects and canceled/reconnecting/disconnected states around every
wait and send. Preserve pinned request_retries=0,connection_retries=0,
auto_reconnect=false,flood_sleep_threshold=0 and request-local raw receive/error
identity. No get_me cache, generic client(request), resolver, exported sender,
helper update, username/business wrapper or reconstructed entity substitutes.

Read and final jobs reuse the actual `_chat_settings_pool` FOUR jobs/plugin,
nonwaiting original account lane and sync_lock, not a second four-job pool.
Own proof entries join existing native combined64 settings proof accounting,
prune/nonce-collision/expiry/revocation paths; no live eviction. The originating
read fixes admission+60s before validation/lock wait. Final admission is clamped
to that SAME expiry; the frozen600s/progress=true registry entry does not renew
it or require synthetic progress. Human waiting holds metadata only: no lock,
DB binding, FD, account-root guard or network task.

For the original read, raw GetUsers([InputUserSelf()]) must yield exactly one
complete human self with exact original authenticated positive signed64 ID and
nonzero signed64 access hash. Then raw GetFullUser(InputUserSelf()) must contain
one matching full_user and one unique complete matching self User. Validate
whole-envelope constructor/flags/byte fidelity and every auxiliary identity;
users/chats<=256 each, no duplicate IDs, min/deleted/bot/support/service identity,
unknown constructors/flags or implicit target fallback. Preserve known first/
last/bio text and TL presence plus original self identity/classification. No
extra account/profile/avatar lookup or file work is needed to issue proof.

At final consume the native tuple exactly once BEFORE invalidating siblings,
retaining it in the actual attempt. Under the original job/lock/deadline repeat
raw self+full reads and require the complete original first/last/bio facts AND
presence, plus exact original identity/classification. A changed field, absent
known self, A–B–A run/support replacement, expiry or original scope loss refuses
before mutation and requires a fresh explicit read/review. Never replace the
review's preservation values with a newer observation.

Send exactly ONE raw account.UpdateProfile with only the changed fields, mapping
bio to about. Preserve explicit empty last/about bytes. Pin request serialization,
TLRequest.read_result and receive constructors, including full known flags and
lossless complete1MiB envelope consumption. Mutation ACK must be the genuine
request-local exact complete User, same ID/hash/human self; never UserEmpty,
Bool, dictionary, unrelated user, cached object or a success-shaped short result.
If edited name fields are present in ACK they must equal requested text; any
contradiction is unknown. A missing first name is invalid. A requested cleared
last name may be absent or empty; omitted last name in a nonempty-name ACK cannot
confirm a requested nonempty last name. Bio is not in this ACK.

After ACK, raw GetFullUser(InputUserSelf()) plus raw GetUsers([InputUserSelf()])
must retain original identity/classification and show every edited field equal
to the exact requested value (clear means known absent-or-empty). Untouched
first/last/bio and their presence must match the original observation. The final
Profile projection comes only from this full postread, strips authority ext and
carries the exact method ACK tuple. Thus final uses at most FOUR supporting raw
RPCs plus ONE mutation, no retries or recursive fanout. User presence/online
counters are validated but are not compare-and-set versions. Username/photo and
other unrelated fields are not claimed unchanged by this editor.

Use local conservative bounds: first name1..64 UTF-16 units with nonblank content,
last name0..64 and bio0..70, well-formed Unicode and no NUL. Empty is clear only
via the explicit App clear variant. These are local supported-subset limits,
not asserted Telegram maxima; longer premium/server-valid text can be refused.
Read text<=32KiB each, raw envelope<=1MiB, App view/result<=128KiB. Validate before
network; no truncation or silent normalization. Preserved longer original fields
may remain untouched if fully known; do not resend them merely to fill a request.

Any possible-write loss, malformed ACK, wrong target, cancellation, deadline,
transport/self/run/support/storage loss or failed/mismatched postread is permanent
unknown for that attempt. Never compensate, resume a partial multi-field patch,
reissue a single field, ingest returned User as a fabricated update, enqueue an
outbox item or restore consumed proofs. Independently received normal updates
may continue; this editor performs no profile/contact/message/cache DB mutation.

## Host correlation, actual work and root removal

Add sealed supporting-read and final-update origins/records, following actual
mutation settlement patterns rather than ADR0072's read-only success. Both retain
original producer/storage/run/self/connection/negotiation, published request ID,
fixed deadline, cancellation, native tuple and SAME actual admitted App allocation.
Read tuple can only originate in the exact original profile.get response. Final
ACK alone seals acknowledged; generic ProfileResult and standard error fallback
cannot manufacture acknowledged/refused or an actual original read.

Scan raw candidate IDs/collisions before serde, including duplicate/alias/string
IDs, older retained reads/finals and sibling family records. Valid response ID
still requires the exact integer wire ID, unique JSON-RPC2.0 envelope and one
result or error. Read/ACK profile results<=128KiB and frames<=132KiB; final result
has exact two outer keys and strict tuple above. Error<=4096/frame<=8192, duplicate-
free known code/message/data with exact numeric/data.code pair. Only strict
original method detail supplies a definite refusal after Host publication;
unknown/unmarked/absent data never settles a fictional no-write outcome.

Use ADR0072's actual first-positive-write publication gate for these new records:
writer owns it across ONE synchronous admit/poll/store, reader before correlation;
never hold it over Pending/await, never mark published before positive bytes.
Do not change sibling behavior or solve the race with a delay/retry.

Caller loss, timeout, malformed live/late frame, canceled sender future, EOF or
local error revokes adoption without releasing original native/network/Host
pending/reader/writer/App work. Drain every actual raw/network task before any
final SDK result/error, including cancellation. Lost completion can require
observed owned process exit plus actual writer/reader/stderr/callback/task drain.
Keep original account lane and SAME FOUR-job owner through that settlement;
no detached synthetic counter or replaced current record. Late success may settle
work but cannot reopen a closed editor, heal unknown UI authority or issue proofs.

Generalize the actual original-root activity primitive introduced for photo reads
to a neutral purpose name and reuse it for both these read/final allocations,
without weakening existing photo protection. Reserve before ANY Host queue await;
the wrapper retains SAME actual consumer owner through command/record/writer/
returned result and releases that owner before removal veto. No DB binding is
held across network. Original gate cancellation atomically excludes later
admission; preflight AND final account deletion check root activity. Refused-
removal rearm/retire retains the same root counter, including equal-ID aliases.
Logical account.stop ACK is not transport/reader closure. Account removal cannot
delete rows/cache/secrets while retained original work exists; shutdown starts
actual Host drain then waits remaining metadata owners without deadlock, and
owned teardown survives lost waiters.

## App review, receipts and invalidation

Use the existing pinned metadata Service FOUR actual jobs and original
AccountStorageObservation/Host producer/run/self/capability identities. Each real
support/final job passes its SAME allocation to Host; no extra worker pool or
unbounded queue. Use short genuine bindings for DB snapshots, drop before network
and reacquire only the original observation. No current-by-ID recapture after a
replacement/rearm, no original authority from a field label or cached own profile.

Extend existing user/contact controls and `userWork(client)` rather than another
client-local pending map. Keep a combined128 live user/contact/own-edit context
limit and at most64 retained own-update attempt receipts in that same user ledger;
no live context/pending/unknown eviction. Native combined64 remains shared with
settings proofs, not another native pool. Reuse account-wide nonwaiting user-action
coordination, so own edits conflict with actual user/contact writes; preview and
final retain account work until actual settlement. Safe read-only values remain
available when proof/receipt capacity is exhausted.

Expose five typed App JSON operations, same exact shapes on socket and Tauri:

```text
readOwnProfileEdit({accountId})
  -> {accountId,userId,accountLabel,profile,context,canEdit}
reviewOwnProfileUpdate({accountId,context,change})
  -> {accountId,userId,accountLabel,before,after,changedFields,context}
discardOwnProfileUpdate({accountId,context}) -> null
updateOwnProfile({accountId,context})
  -> {attempt,accountId,userId,status}
ownProfileUpdateStatus({attempt}) -> {attempt,accountId,userId,status}
```

Every shown field is required and each object closed. Read `profile` is either
known `{firstName,lastName,bio}` strings or null; userId/context nullable only on
read-only unavailable view, canEdit=false. Labels remain safe original literal
text, never IDs/phone lookup targets. Actionable read requires all concrete fields
and exact opaque random128-bit App context. Review before/after are known closed
three-string values, changedFields ordered unique firstName/lastName/bio literals,
and context a NEW distinct one-use App review token from the same original expiry.

Change is closed with all three field intents required. firstName is
`{kind:"preserve"}` or `{kind:"set",value:string}`; lastName/bio additionally allow
`{kind:"clear"}`. Set requires nonempty text; clear is deliberately mapped to the
empty native string. No null/undefined/extra fields or caller user/label/proof/
read ID/attempt override. Review is local, consumes the exact read context, fixes
the exact before/patch/after and expiry and performs no network mutation or fresh
lookup. It cannot change a previous review in place.

Discard is a pure synchronous App context operation: consume the exact retained
unused read/review token and its original authority, without a Native RPC, DB
lease, worker job or new observation. Missing/already-discarded tokens return
null idempotently; malformed params remain invalid. Foreign tokens cannot revoke
another account. An old/expired/revoked token is removed without invalidating a
newer current read/review: never recapture by ID or revoke a newer Host lineage
while disposing a late old result. A consumed final/pending receipt cannot be
canceled, erased or changed by discard. Use exact-token discard on pre-final
Cancel/card disposal and late unadopted read/review cleanup.

Final captures/consumes that
exact review synchronously before awaits and invalidation; no fields in final.

Receipt attempt is a random128-bit opaque token; status is exactly pending,
acknowledged, refused or unknown. Reserve the full safe receipt BEFORE possible
final publication. Status performs lookup only, no RPC/readback/renewal/retry.
Retain safe labels/field names internally, never native tuple/hash/raw error text,
paths, duplicate name/bio drafts or a forged canonical Profile in receipts.
Both final transports are nonreplayable; malformed/lost possible-dispatch replies
remain unknown/retrySafe:false. Invalid/stale/prepublication refusals can use
existing safe App errors. A proof cannot disappear while its unknown receipt is
needed. At capacity refuse another attempt instead of losing uncertainty.

Admitted authority-producing own reads, reviews and final/user/contact actions
revoke related account user/edit proofs BEFORE their awaits, even on failure;
final first consumes its own tuple so invalidation cannot select a new one.
Native instruments these ingress paths independently, not only App callers.
Revoke ADR0072 own/sender/contact photo proofs for the edited original account/self
and close installed photo sessions immediately on own-edit admission; exact late
opens/sources cannot resurrect them. In-flight actual byte readers retain original
FD/binding/root work until completion despite session registry removal.

Add narrow App-only change `{kind:"profileInvalidated",accountId,userId}` for
revoking original observed self cards/photo authority across connected clients;
it reports observation invalidation, not successful remote mutation. It causes
no automatic fetch, global reset, unrelated thread/viewer/composer/draft/reply/
caption/files/outbox clearing or account-label rename. Native method inventory
and Core protocol events remain unchanged. Host actual observation identity and
App source scopes enforce revocation even when the UI misses the event; lag/reset
must discard old edit/photo authority without replay. On acknowledged receipt
require explicit fresh Read before another edit; ordinary profile labels elsewhere
may remain previous observations until their normal explicit refresh.

## UI and acceptance after root review

Show **Edit my name and bio** only in the own card with actual native/App support,
exact reviewed capability, fresh original own observation and an active change
subscription completed BEFORE read/action admission. No sender/contact editor,
background profile/photo fetch or save on blur/Enter/mount/locale/focus. Render
safe literal account/person labels and preserve exact drafts per original owner.
Changing account/run/self/support/observation invalidates current proof/review;
keep drafts labelled previous values without transferring them to another owner.

Use explicit preserve/change/clear choices, local bounds, an immutable review
showing account and before/after for each selected field, a clear warning for
last-name/bio removal and a named **Save my profile changes** button plus Cancel.
Cancel before final sends no mutation and consumes the review. Pending disables
related own/user writes through actual settlement. Display localized RU/EN
acknowledged/refused/unknown states and retained unknown receipts across remount,
account A–B–A and transport loss. No success-shaped optimistic profile or automatic
refresh/retry. Escape closes review/editor with focus return; no default focused
Save, shortcut submission or loss of unrelated draft controls. Photo closes first
on admitted update, and ordinary card Escape ordering remains coherent.

Required later isolated cloud cases:

- Exact original own full read and all seven nonempty change subsets; explicit
  last/bio clears, known absent/empty projection, long preserved fields and
  requested-vs-ACK-vs-full-readback distinction. Only one raw UpdateProfile.
- Frozen omitted/null/empty/False/extra/duplicate semantics, unsupported username/
  photo/remove forms, boolean/string/version aliases, missing API/handler/pins,
  human/min/bot/deleted/support/foreign-self and all local bounds before dispatch.
- Native proof/read ID collisions/reuse/expiry, no-op/changed preservation state,
  self/hash/run/caps/storage A–B–A, malformed/full envelope/flags/auxiliary identities;
  unmarked SDK errors never mean server refusal. Strict400 allowlist and tuple
  detail vs forged/absent/wrong-pair data; missing bio readback stays unknown.
- Actual positive-write publication race, prewrite/Pending/partial/held flush,
  malformed/late replies/EOF/cancel/timeout/stop/lost completion/process drain;
  same actual4 jobs and original root veto survive caller/removal/shutdown loss,
  repeated refused-removal rearm and account alias replacement. No job renewal.
- App proof and64 receipt capacity, exact immutable local Review, pure exact-token
  discard/late cleanup versus a newer generation and consumed final, source watches,
  socket/Tauri raw validation and loss; UI pending/unknown cannot be dropped or
  retried by remount, explicit read or status. Exact photo source detach/disposal/
  late-source rejection preserves unrelated main viewer/drafts.
- First changed EN/RU desktop/375 review, explicit clears, long literal labels,
  focus/Escape and receipt surfaces inspected once; required full same-source
  Actions with existing SDK/Host and genuine ProfilePhoto WebKit markers retained.

Root accepted the API1.12 tuple/error-detail amendment, separate complete-own edit
fields and ordinary-DTO null separation, complete-own empty-field
mapping, original Native preflight/ACK/postread, Host actual settlement/root hold,
App user-ledger coordination and narrow photo invalidation together. Protocol source implementation starts first; its exact typed seam must
be reviewed before Native/Host builders, then App/UI consumers. Follow with one
focused independent boundary
review and coherent final cloud verification. This accepted design supplies no runtime,
real-account success, inventory or readiness promotion.
