# Release readiness

A verified Linux x86-64 build is ready for the agreed Telegram and MAX scope.
Live account acceptance remains open.

Latest verified production source `3a6ceedf3ac0b3edadcaa45bf3877ef0029603b8`,
public `25cd12ecad99ab48ec416a298970a7a8077afe7c`. All 1323 committed build
files and modes matched. UI 724, SDK 725, fake 9, MAX 352 and Telegram 5151 tests
passed. The run also passed browser actions, the Rust workspace, Clippy, Core
without default features, native Host and WebKit checks, and conformance.
The portable Linux bundle uses both executables verified in that run.
[Verify run 48285629075](https://github.com/C0fuge/66640debf9f91471/actions/runs/48285629075).

API 1.18 and schema 17 add reviewed MAX group creation with one saved contact,
albums of two to ten photos or supported MP4 videos, and per-item cached
preview, download and save. Contact Hub preserves item order and sends one
album as one message. A lost confirmation keeps the exact local attempt and
blocks a duplicate send with the same staged files.

MAX also offers a server history check in date search. It returns up to
100 messages before the selected cutoff and keeps the sample separate from
the local thread. The native endpoint uses timestamps, so it cannot establish
an exact continuation at equal timestamps or prove a history gap is closed.

Previously verified production source `cc10c7aa0754deadafe8edfb8c2fb0dac42235fa`,
public `f5f627bc9f2a1f4a214854815b63c31eb348480c`. All 1316 committed build
files and modes matched. UI 718, SDK 722, fake 9, MAX 338 and Telegram 5151
tests passed, along with browser actions, the Rust workspace, Clippy, Core
without default features, native Host and WebKit checks, and conformance. The
report verifies both Linux x86-64 executables. [Verify run 47912474785](https://github.com/C0fuge/66640debf9f91471/actions/runs/47912474785).

API 1.17 adds a bounded Telegram ghost status profile. Contact Hub requests
offline once at enable or authenticated reconnect and suppresses outgoing
read, typing, reaction-read and mention-read actions while ghost mode is active.
Telegram controls the status shown to recipients. MAX accounts can connect
while the global read and typing suppression is active.

MAX adds cached date navigation, dynamic folder display and ordinary rule
editing, MP4 video upload from the composer, confirmed own name and bio edits,
and reviewed group or channel join and leave. A confirmed approval request
appears as a distinct terminal receipt without creating a local chat. An immediate
join opens only after fresh membership confirmation. Precise native history
continuation still needs a cursor that distinguishes equal timestamps and confirms
completion. Native group creation needs a reviewed contact-selection path in the
desktop. Albums require a message model and download path with several attachments.
Live accounts and server effects remain unverified.

Previously verified production source `e9aeb625125c6c0e76759dbbe2397409f9ba4298`,
public `877bc0d6e794f094869587da35780231a010379b`. All 1314 committed build
files and modes matched. UI 714, SDK 719, fake 9, MAX 312 and Telegram 5146
tests passed, along with browser actions, the Rust workspace, Clippy, Core
without default features, native Host and WebKit checks, and conformance. The
report verifies both Linux x86-64 executables. [Verify run 47892568257](https://github.com/C0fuge/66640debf9f91471/actions/runs/47892568257).

Telegram adds 16 methods for exact inline-button callbacks, voice transcription,
GIF search and send, custom emoji, active stories with a selected media preview,
privacy and two-factor controls, reaction effects and reviewed Stars reactions.
Telegram covers 129 of the 130 Core-to-plugin method names including SDK
lifecycle and auth. Capability and target checks still limit individual
operations. Contact Hub's local ghost mode suppresses read receipts, typing and
desktop notifications. Server-wide ghost behavior stays unsupported.

MAX adds bounded recent history, ordinary media and profile photos, contact and
group operations, reactions, pins, manual folders and observed chat muting.
The composer creates ordinary polls and forwards one reviewed message within
the original platform account. The application adds a local passcode lock,
Linux desktop notifications, chat appearance settings, cached HTML or JSON
export, and offline database restore with every restored account disabled.
Exact MAX history continuation, dynamic folder rules, albums, and reviewed
group lifecycle and profile writes still need coverage. The verification used
isolated fixtures. Live account behavior, Stars charges and a real desktop
notification panel still require acceptance.

Previously verified production source `077c123c14ed8dad195d89e6ebaceb6ec108c00e`,
merged as `2fab751cf3e37b5c54d5c91f80981f2c99fe8f9b`, public
`1e3247680e4873641e29e18ddb9fdbb7cdc73d34`.
Verify passed UI700 / SDK717 / fake9 / MAX278 / Telegram5124, workspace,
Clippy, conformance, both native evidence gates and two x86-64 ELF executables.
All 1254 committed build files and modes matched before and after the merge.
[Verify47796204076](https://github.com/C0fuge/66640debf9f91471/actions/runs/47796204076).

App150 and native Telegram113/130, API1.16 and schema16. The verified snapshot
includes explicit current-account Telegram sign-out under ADR0077, bounded saved
GIF viewing, system appearance, optional Linux tray and minimized startup,
WAL-consistent SQLite backup and disabled offline legacy import. The portable
Linux package uses the same CI binaries and locked plugin sources. Its isolated
Ubuntu 24.04 run installed both plugin environments, exchanged SDK lifecycle
requests with Telegram and MAX, and opened the desktop with two discovered
plugins and zero accounts. [Portable Linux smoke](https://github.com/C0fuge/66640debf9f91471/actions/runs/47802417314).

Patch `4f6583b7` only synchronizes two test
checkpoints and passed both focused real Host capacity tests.
[Core slot settlement](https://github.com/C0fuge/66640debf9f91471/actions/runs/47797862675).

Previously verified production source `efbae8e98c7ad93c84a78b5d5ad209abd41cc3a5`,
merged as `c6e13bd3b0959d0e4684a8198c8ae20ff25a8db0`, public
`87a2b606562acc617c6d5d455a4a312cad699e20`,
[Verify47678487346](https://github.com/C0fuge/66640debf9f91471/actions/runs/47678487346).
Complete quick/browser and Rust evidence gates passed: UI679 / SDK707 / fake9 /
MAX278 / Telegram5050, workspace and no-default Core, clippy, conformance/tutorial/
templates and both required actual Native SDK → MTProtoSender → Host and genuine
ProfilePhoto WebKit markers. Two regular mode755 ELF64 binaries verified
(contact-hub132766968 bytes; ch22457904 bytes). All1197 committed build sources,
modes and inventory matched before/after merge; four cloud gate files matched.

App144/nativeTelegram108/129 (21 pending), API1.15/schema16 adds ADR0076's explicit
original ordinary Telegram custom-folder rule editing: five categories and three
state exclusions. Fresh complete original definitions and self, immutable human
Review/Apply, exact whole-definition preflight and one filter-present upsert retain
all unedited title/entities/icon/color/order/tags and explicit peer references.
Only the genuine original BoolTrue acknowledgement settles success. Sealed original
reference counts support local expression guards; they are not membership totals.
Stable pending/unknown receipts, pure manual lookup/exact late cleanup, shared actual
ownership and old manual-folder/refresh mutual fencing remain enforced. No optimistic
membership/cache write, hidden postread, automatic retry or no-effect inference.
No server CAS: another client can change definitions after preflight and its changes
may be overwritten. Shared/special/default/local folders, explicit peer edits and MAX
rule editing remain outside this slice. Focused source reviews/concrete closures,
coherent CI and all14 changed visible EN desktop/RU375 captures accepted. Real-account
server effects remain unverified. This closes ADR0076, not whole-app readiness;
continuous development remains active.

Previously verified production source: `ca53dfc3fdf00fd5917711d6a991fefc5590c840`,
merged as `f31d5112543addab17412c478671dd0da8d61894`, public
`a325f92b110946cb0d2ba11ba7e9aaa80cfeaccb`,
[Verify47658170073](https://github.com/C0fuge/66640debf9f91471/actions/runs/47658170073).
Complete quick/browser and Rust evidence gates passed: UI658 / SDK698 / fake9 /
MAX278 / Telegram4853, workspace and no-default Core, clippy and required actual
Native SDK → MTProtoSender → Host plus genuine ProfilePhoto WebKit markers. Two
regular mode755 ELF64 binaries verified (contact-hub130477832 bytes; ch22417328
bytes). All1168 committed build sources, modes and inventory matched before and
after merge; four cloud gate files matched separately.

App140/nativeTelegram106/128 (22 pending), API1.14/schema16 adds ADR0075's explicit
original-account main-list pinned-chat ordering. A complete original ordinary
2..64 roster supplies a local full permutation draft, immutable human Review and
explicit Apply. Fresh original preflight precedes one force-absent native request;
only its genuine original BoolTrue acknowledgement settles success. Stable
pending/unknown receipts, pure manual lookup and exact late unused-token cleanup
retain original actual account/writer/transport ownership through owned drain.
Rejected pure socket lookup/cleanup preserves its original classification/scope.
Legacy broad setter nullable/Empty behavior remains compatible. The fresh editor
shows observed server order; existing cached main-list sorting remains unchanged.
Archive/custom folders/forum/Saved subdialogs, pin/unpin/force operations and MAX
reviewed ordering are unsupported in this slice. Focused source reviews/closures,
full coherent CI and all15 changed visible EN/RU desktop/375 scroll crops are
accepted. Real-account/server effects remain unverified. This closes ADR0075,
not whole-app readiness; continuous development remains active.

Previously verified production source: `0f89a5eb2482a1e22500dbc2105ffadad1576f0f`,
merged as `8e9014907c93acfaab826420af42b62638d7fd40`, public
`11e672094bc3187a5a16d6ac2f9ebf354d7d5b3a`,
[Verify47566767202](https://github.com/C0fuge/66640debf9f91471/actions/runs/47566767202).
The complete quick/browser and Rust evidence gates passed: UI645 / SDK690 /
fake9 / MAX278 / Telegram4737, both required Native SDK → MTProtoSender → Host
and genuine ProfilePhoto WebKit markers, plus two regular mode755 ELF64 binaries
(contact-hub128367040 bytes; ch22387496 bytes). All1138 committed build sources,
modes and inventory matched the tested sanitized tree before and after merge;
four cloud gate files matched separately.

App136/nativeTelegram104/127 (23 pending), API1.13/schema16 includes ADR0073's
explicit own name/bio editing and ADR0074's original-account self leave for an
ordinary joined basic group, supergroup or broadcast channel. The leave flow
requires an original immutable review and explicit acknowledgement, submits one
correlated original native mutation and retains nonretryable pending/unknown
receipts with manual lookup. It preserves cached conversations, history and files.
Original actual account/thread/send/writer/transport ownership survives caller
loss until settlement or owned drain. Legacy broad empty leave compatibility is
preserved. Creators/special peers/topics and unsupported forms refuse; MAX's
reviewed leave remains unsupported. Focused source reviews and concrete closures
are accepted, and all ten new EN/RU desktop/375 visible captures were inspected.
Real-account/server effects remain unverified. This closes ADR0074, not whole-app
readiness; continuous development remains active.

Previously verified production source: `47d43b26526ee77839e4dceaa32537a4caaee238`, public
`9b0be5374bc2347dd9a5242ee86ac0cc409c36de`,
[Verify47410604416](https://github.com/C0fuge/66640debf9f91471/actions/runs/47410604416).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 123163728 bytes and ch 22350200 bytes. All1086
committed build sources, modes and inventory matched staged merge tree
`ef0d008dce0165183345f6c96cc9ceca2ba6b02a` before status documentation updates;
four cloud gate/collector files also matched. UI622 / SDK671 / fake9 / MAX278 /
Telegram4513 and required Rust/Clippy/build/D-Bus/no-default/integration/browser/
native WebKit gates passed. Both actual Native SDK → MTProtoSender → Host and
genuine ProfilePhoto descriptor/route/Close/old-token markers are mandatory.
Four changed own/sender/contact/empty EN/RU desktop/375 surfaces were inspected.

App127/nativeTelegram102/127 (25 pending), API1.11/schema16 adds explicit viewing
of one returned static profile photo from an original own/sender/ordinary-human
lookup observation. No automatic fetch, gallery, history total, current-avatar,
original-resolution, save/export or photo mutation claim. A successful empty
request means only that no photo was returned for that request. The bounded
Telegram subset requires original authenticated human identity, original numeric
session peer, one listed photo and same original sender DC; unsupported peers,
video photos, cross-DC files and redirects refuse without fallback/retry.

Purpose-specific five-minute metadata proofs never carry file/DB leases through
human waiting. Actual four-job Host/App/network/writer/file work survives caller
loss until settlement or owned process drain; account-root removal protection
survives refused-removal rearm. First-write publication and original response
correlation are synchronized. Genuine anchored private cache readers validate
full static containers and recheck original source/row on byte reads; existing
two-session/four-reader limits and guarded image transport remain. UI uses one
client-wide open/source lane and disposes exact old/late sessions. MAX remains
unsupported for this method. Real-account behavior remains unverified.
This closes ADR0072, not whole-app readiness.

Previously verified production source: `20d45d5c022a3808496255ec02ad67948d11c5c5`, public
`805bf2b1a5ec83c221f34b9985589d562bb71085`,
[Verify47190285632](https://github.com/C0fuge/66640debf9f91471/actions/runs/47190285632).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 122417376 bytes and ch 22350200 bytes. All1068
committed build sources, modes and inventory matched staged merge tree
`08f657b907b0bc6c16cda5d4b19c211b2bd0b8be` before status documentation updates.
UI608 / SDK671 / fake9 / MAX278 / Telegram4343 and required Rust/Clippy/build/
D-Bus/no-default/integration/browser/native WebKit gates passed. The dedicated
actual Native SDK → MTProtoSender → Host unmarked-send boundary test passed;
its exact single-test marker is required by the compact report. Six new EN/RU
desktop/375 review/unknown surfaces were inspected once, with changed mobile
unknown headers accepted after their targeted repair.

App126/nativeTelegram101/127 (26 pending), API1.11/schema16 adds explicit bounded
self-only whole-chat history clearing for an ordinary human DM or active joined
unmigrated basic group on the original account. A fresh exact original read,
latest positive message boundary B and immutable human Review authorize one
finite clear attempt. Channel/supergroup/forum/topic, bot/service, Saved Messages,
migrated and revoke-for-everyone scopes remain unavailable. A sole genuine final
zero-offset acknowledgement followed by the original atomic local commit removes
ordinary cached messages through B; later messages, scheduled work, drafts,
retained send receipts, downloaded/exported files and backups are preserved.
No secure erase, retry, repair or deletion of other participants' copies is claimed.

Durable watermark/generation checks reject covered ingress and old projections.
Native/Host/App retain actual shared4/account/thread/send/transport/DB ownership
through original work settlement or owned process drain, including caller loss.
Unresolved sends veto clear admission; unmarked errors or malformed send results
cannot release their original fence. The twelve-family combined64 ledger retains
pending/unknown receipts in the live client. Lost events recovered as reset discard
old UI rows, navigation, viewers and previews and reject held pre-reset successes;
unknown outcomes preserve cached-content uncertainty. Original authority deadlines
expire independently without a final/status request. API1.11 is opt-in; the broad
frozen legacy contract is unchanged. Real-account behavior remains unverified.
This closes ADR0071, not whole-app readiness.

Previously verified production source: `b42e7be`, public
`ddf63921ce3722cdd737170b02e5a2170125eff6`,
[Verify47039769266](https://github.com/C0fuge/66640debf9f91471/actions/runs/47039769266).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 118428576 bytes and ch 22329072 bytes. All1026
committed build sources, modes and inventory matched staged merge tree
`50a574d2722ed160da5c0766b9238fb3ddc4b8f6` before status documentation updates.
UI580 / SDK630 / fake9 / MAX278 / Telegram4137 and required Rust/Clippy/build/
D-Bus/no-default/integration/browser/native WebKit gates passed. Six FIRST join
EN/RU desktop/375 form/review captures were inspected once; changed RU375 reply
preview focus was also inspected after its browser regression passed.

The previously verified App123/nativeTelegram100/127 (27 pending), API1.10/schema15 adds explicit original
account joining by one literal private invite. Only a genuine expiring Peek for
an ordinary private nonforum supergroup, matching Full facts and an immutable
human Review can authorize one named Join. Already-member observations and
ID-less/unsupported previews grant no Join or adoption authority. The frozen
`group.join_by_link` contract stays intact; `group.preview_join_by_link` is pure.
One original raw import requires rich wrapped ACK, a self-join service witness,
and genuinely new self/Already/Full/self-participant confirmation. Unexpected
request-sent/WebView, loss or drift remain unknown and nonretryable.

Native/Host/App share original account work and the eleven-family combined64
ledger. Actual writer/transport/read/DB ownership survives caller loss until
settlement. Canonical adoption reads issue no settings mutation proofs; new-row
insertion is conditional, and every Open checks the exact original row after
ordinary navigation preparation. Secret review links expire or revoke without
waiting for a later action. Pending/unknown receipts persist in the live client;
no retry, leave, repair, rollback, cold-start recovery, server CAS or sole-causation
guarantee is added. Real-account behavior remains unverified. This closes ADR0070,
not whole-app readiness.

Previously verified production source: `80feadd`, public
`6c0acec4083bd9582f04830500e4f4600256b265`,
[Verify46946082134](https://github.com/C0fuge/66640debf9f91471/actions/runs/46946082134).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 115841112 bytes and ch 22311504 bytes. All999
committed build sources, modes and inventory matched the staged merge before
promotion status documentation updates. UI564 / SDK562 / fake9 / MAX278 /
Telegram4006 and required Rust/Clippy/build/D-Bus/no-default/integration/browser/
native WebKit gates passed. Six first EN/RU desktop/375 creation form/review
captures were inspected once. Focused virtual History rows now remain mounted
through range changes; the wheel-away/same-control regression passed in CI.

The previously verified App120/nativeTelegram98/126 (28 pending), API1.9/schema15 adds explicit original
private basic group creation for self plus one chosen existing ordinary contact.
Choose contact, exact title, fresh inherited default auto-delete period and an
immutable Review precede one named Create action. The existing frozen
`group.create` stays unchanged; additive `group.preview_create` is pure.
One original raw CreateChat, rich acknowledgement and fresh exact two-person
roster/dialog/self/contact/default-TTL confirmation are required. No channel,
supergroup, public group, photo, description, repair, rollback or retry is added.

Only actual settled original refusal evidence can say the group was not created.
Possible-write loss, missing invitees and post-state drift remain permanently
unknown and nonretryable. Original Native/read/DB jobs retain shared work,
account/thread/storage ownership until real settlement. Conditional absent-row
ingestion uses the ordinary writer/change bus; every Open verifies the exact
original row after ordinary navigation preparation. Pending/unknown receipts
persist within the live client, without cold-start recovery. There is no server
CAS, idempotency or sole-causation guarantee. Real-account behavior remains
unverified; this closes ADR0069, not whole-app readiness.

Previously verified production source: `13566b0`, public
`34de969064111ab4e8a9e03c1098b02e4ccac87e`,
[Verify46892902406](https://github.com/C0fuge/66640debf9f91471/actions/runs/46892902406).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 112934784 bytes and ch 22296352 bytes. All 970
committed build sources, modes and inventory matched the staged merge before
promotion status documentation updates. UI546 / SDK455 / fake9 / MAX278 /
Telegram3804, App635/Core349 and required Rust/Clippy/build/D-Bus/no-default/
integration/browser/native WebKit gates passed. Six first EN/RU desktop/375
selected-image form/set/replacement-review captures were inspected once;
subsequent changes affected transport, ownership and test readiness only.

The previously verified App116/nativeTelegram96/125 (29 pending), API1.8/schema15 added explicit original
static photo set/replacement in a whole private unlinked ordinary supergroup/
forum parent. Choose, full-image display, Review and named Set/Replace use the
same selected immutable bytes. The supported image profile is opaque RGB8 square
PNG, 160..1024 pixels and at most1MiB, fully decoded by Core; JPEG, alpha,
metadata-bearing/animated PNG, crop and re-encoding remain unsupported.
Original request-bound Host byte delivery, native source correlation, fixed
600-second review lifetime and shared resource/proof ceilings precede at most
eight sequential parts and one final edit. Strict new-photo acknowledgement and
fresh full readback are required. The existing omission-only removal stays intact.

Human review retains sealed metadata; actual final FD/storage/work ownership
survives caller loss until original Native and callback settlement. Claimed,
consumed or uncertain Source bytes and charges remain retained, without replay or
cleanup authority. Pending/unknown UI receipts survive navigation/remounts within
the live client; cold-start UI history persistence is not provided. Unknown
outcomes are permanently nonretryable. There is no server CAS, server-output byte
equality or sole-causation guarantee. Real-account behavior remains unverified;
this closes the bounded ADR0068 checkpoint, not whole-app readiness.

Previously verified production source: `ccf1f48`, public
`8178685bfb0f90ea7d8d925466dc0ee2b210b784`,
[Verify46789813386](https://github.com/C0fuge/66640debf9f91471/actions/runs/46789813386).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 108148064 bytes and ch 22212960 bytes. All 940
committed build sources, modes and inventory matched the staged merge before
promotion status documentation updates. UI534 / SDK371 / fake9 / MAX278 /
Telegram3592 and required Rust/Clippy/build/D-Bus/no-default/integration/browser/
native WebKit gates passed. Six first EN/RU desktop/375 photo form/review captures
were inspected once; later changes affected review cancellation and focus only.

The previously verified App109/nativeTelegram95/124 (29 pending), API1.7/schema15 adds explicit removal
of one current static group photo in a whole private unlinked ordinary supergroup/
forum parent. Existing fresh chats.get supplies minimal present/absent/unavailable
state; original complete received photo/self/group/rights/settings facts stay
private. The original sixty-second proof, ninth-family shared capacity and actual
job lifetime cover one raw removal, strict rich RPC acknowledgement and genuinely
new dual-empty readback. Missing/failed self subreads never imply absence. Unknown
effects remain nonretryable; there is no server CAS or sole-causation guarantee.
Native modal reviews remain visible across mobile resize; full unresolved history
cancels the captured review without renewing its deadline or evicting receipts.
This removal checkpoint preceded the upload/replacement subset above; real-account behavior remains unverified.

The previously verified App107/nativeTelegram94/124 (30 pending), API1.7/schema15 adds bounded aggregate
join-request paging, a pure selected-pair preview and one explicitly reviewed
approve/decline answer for an existing current-actor-owned permanent request-gated
invite in a whole private unlinked ordinary supergroup/forum parent. Original
date/InputUser cursors, received rights/source provenance, immutable page selection,
one-use pair evidence, shared eight-family capacity and actual work lifetime are
required. A bounded rich RPC acknowledgement and genuinely fresh complete observed
post-state confirm success. Decline has no unique request-incarnation receipt;
identical re-requests and concurrent actors prevent a sole-causation or server-CAS
claim. Unknown effects remain nonretryable. Real-account behavior is unverified.

The previously verified App104/nativeTelegram91/123 (32 pending), API1.6/schema15 adds pure selected-user
administrator preview, explicit promotion with base administrator access, fixed
eight-rights editing and rank-absent demotion in whole private unlinked ordinary
supergroups/forum parents. Received whole-mask provenance, exact original self/
target/role/rank/ceiling, one-use evidence, shared seven-family capacity and actual
job lifetime remain required. Strict participant-transition acknowledgement and
fresh targeted readback confirm success; uncertain effects are never retried or
repaired. Existing rank is preserved literally; unsupported profiles stay read-only.
There is no ownership transfer, arbitrary map/rank editor, server CAS or promise
against a concurrent administrator write. Real-account behavior remains unverified.

The previously verified App102/nativeTelegram89/122 (33 pending), API1.5/schema15 adds a pure original
member/group pair preview and explicitly reviewed permanent ban or pure permanent
unban in whole private unlinked ordinary supergroups, including forum parents.
Exact original identity, current-self authority, target role and received mask/date,
one-use evidence, shared actual job lifetime, strict rich acknowledgement and
new targeted readback are required. No partial-rights reset, finite ban, admin
demotion, basic-group removal, automatic retry or reinvitation occurs. Unsupported
and normalized forms remain unavailable or permanently unknown after dispatch.
Real-account ban/unban behavior is unverified; this is a bounded feature checkpoint.

The previously verified App100/nativeTelegram87/121 (34 pending), API1.4/schema15 adds a pure original
contact/group pair preview and explicitly reviewed one-contact invitation to a
whole existing ordinary group. Exact original contact/self/group/rights and
absence/pending-request evidence, one-use proofs, shared actual job admission,
strict rich acknowledgement and genuine membership readback remain required.
No contact is selected automatically; no link fallback, request approval, optimistic
membership or automatic retry of uncertain actions occurs. Existing topics and
composer state stay intact. Real-account invitation behavior remains unverified.

The previously verified App97/nativeTelegram85/120 (35 pending), API1.3/schema15 now includes the three
ordinary-member default permission switches plus eleven modern sending defaults:
text, six media types, stickers/GIFs/games/inline bots together, link previews,
polls and reactions. Exact K3/K14 profiles and original writable keys gate the
same permission methods. Unsupported legacy/dependency forms retain only the
three base switches; no flag normalization or hidden dependency change occurs.
Actual received mask/date evidence preserves all unsubmitted pinned flags;
missing evidence is read-only. Exact original rights, one-use proofs, shared
admission, strict rich acknowledgement and whole-rights fresh readback remain
required. Broader forms and individual permissions remain follow-up. There is
no server CAS or lost-update protection promise; real-account behavior is unverified.

The previously verified App95/native84 checkpoint added transient observation,
explicit reuse and confirmed replacement of an existing self-owned permanent
group invite link. Exact original rights, one-use fresh proofs, bounded lifetime,
shared admission, strict replacement acknowledgement and readback are required.
Links stay out of durable caches and action receipts. Missing-link creation and
other invite types remain unfinished; real-account behavior is not verified.

The previously verified App93/native83 checkpoint added a fresh whole-
supergroup slow-mode view and explicitly confirmed setter. Known Off is distinct
from unknown; the eight advertised intervals are 0, 5, 10, 30, 60, 300, 900 and
3600 seconds. A current creator or ban-users admin observation, original peer/
self/run/capabilities, one-use fresh proof, shared account admission and exact
readback are required. Basic groups are not migrated and topics are not silently
retargeted. Ordinary members remain read-only in this conservative subset.
Pending/unknown group receipts and drafts survive remounts; unknown actions are
never automatically replayed. Other clients can race a write; there is no server
CAS or isolated mutation guarantee.

Group title/about, manual folders, finite timed mute/unmute and conservative
auto-delete controls remain verified. Full Telegram permissions, forever/inherited
reset, scheduling creation, TGS GUI animation, dynamic folder rules, remaining
client features, desktop lifecycle, backup/import/export, packaging/performance
and real-account acceptance remain unfinished. MAX continuation remains
unsupported. Recurring isolated GC timeouts passed later with cause unproved; bounded
timeout-only diagnostics preserve the original wait and success conditions;
scheduled fixture seeds use one canonical-writer transaction. Counts are not
readiness percentages. The 04:00 MSK quota check reported 7% weekly use, below
the owner's 40% stop threshold.

Detailed history: [BUILD_PLAN.md](BUILD_PLAN.md).

| Area | Release status | Required result |
| --- | --- | --- |
| Core/plugin/SDK foundations | Implemented; ongoing regression gate | Preserve ownership, transport, idempotent ingest, honest unknown outcomes and compatibility. |
| File selection/send/download/save | Bounded single-file flows and lifecycle verified | Source and Ready reclamation, actual native observations/descriptor closure, durable delivery history and quota settlement are integrated. Remaining media/album/client features belong to the parity inventory. |
| Reference index | Extraction/backfill primitives and live negative checks verified | Bounded initial historical backfill is integrated into actual Core lifecycle; complete current coverage and exclusive consistency remain prerequisites for physical reclamation. |
| Telegram parity | Partial | Close the pinned method/feature matrix and matching UI, including remaining media/creation/sticker/folder/topic and related client features. Method count is not UI readiness. |
| MAX parity | Partial | Complete history continuation and the remaining pinned client features; retain acknowledged-only mutations and honest unsupported/unknown states. |
| Thread/composer/media UX | Partial | Complete the agreed inventory in REBUILD_PROMPT sections6/9 with paired backend capabilities, keyboard/accessibility and responsive checks. |
| Themes/settings/i18n | Named palettes, system theme, accents, bubble overrides, chat appearance and RU/EN verified | Check live desktop appearance. Accents affect accent elements and both message directions stay left-aligned. |
| Notifications/tray/app lock | Linux notification handling, optional tray, minimized startup and local passcode covered by synthetic tests | Verify delivery and activation on a real desktop panel. |
| Backup/restore/export/import | WAL-consistent DB backup, offline restore and legacy import with disabled accounts, and cached chat export verified | Review actual account rebinding and switch-over. |
| Packaging/performance | Portable Linux bundle passed isolated Ubuntu 24.04 installation and startup without accounts | Verify update and desktop close/tray behavior, and profile within resource constraints. |
| Real accounts/desktop acceptance | Not performed | Prepare concrete checks first; actual sign-in/session/data actions require appropriate owner participation/authorization. Never use real accounts as synthetic fixtures. |
| Legacy switch-over/deletion | Not authorized in this work stage | Preserve old data/sessions. Import/session copy, backup and actual verification must precede any separately authorized deletion. |

Scope remains the agreed Telegram/MAX feature set. WhatsApp/Discord are later
work, not substitutes for finishing the first two. Chats remain per platform.
No hidden cloud coding agents or local heavy builds are required: use actual
available tools, keep power-saver/VPN intact, and run heavy verification in Actions.

Genuine directory ownership is now bound to the actual Core; active scoped
filesystem descriptors retain its real kernel lock through actual close.
The reference writer with a reserved inline FULL slot and actual bound reader
exclusion are verified. Point inspection grants no later cleanup permission.
Schema9 retains exact uncertain journal identity only as negative history; it
never frees resources or resumes work. Actual locked pre-Host negative startup
and sticky visible storage-failure fencing are verified. Actual Ready and
consumed Source retirement passed full cloud gates with real unlink/fsync/FD
closure and exact catalog/charge settlement, and are integrated. Unknown delivery,
missing canonical evidence and cold restored records remain retained; metadata
alone never authorizes physical cleanup.
Initial backfill is verified metadata only; it is never filesystem or reader-
closure authority.
