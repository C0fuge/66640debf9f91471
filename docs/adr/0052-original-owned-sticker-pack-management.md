# ADR 0052: Original-owned ordinary sticker-pack installation and removal

Accepted by primary, 2026-11-30. Isolated successor to App74, whose cloud gate is
pending. No candidate or dependency is production until full paired gates pass.
Exactly two App operations (candidate76) and one existing frozen native method,
stickers.install, are implemented. API1.3/schema15 remain unchanged. No new frozen
method, capability, result field, migration, Core/outbox grant or SDK change.

## Settled native and product semantics

stickers.install({account_id,pack_id,installed:bool})->Empty uses stickers.manage.
True is ONE InstallStickerSet(original InputStickerSetID,archived=False); false is
ONE UninstallStickerSet(original InputStickerSetID), not archive/inverse toggle.
Fresh full exact original pack pre/post attests ordinary kind/id/hash/documents,
known installed_date and desired state; true also nonarchived. Fresh true/false
no-op may return confirmed target-only success. GetAllStickers absence never proves
uninstall because archived sets are absent too. Original p resolves before any await.
InstallResultSuccess AND InstallResultArchive confirm installation; Archive additionally
archives older sets. Frozen Empty attests ONLY requested target desired state.
UI explicit install warning says Telegram may archive older packs and this view
cannot list affected packs. Never claim no other changes or suppress Archive.
Uninstall requires exact native BoolTrue. Unknown/lost/malformed/postread/control
failure after possible dispatch is unknown/retry_safe:false. Trusted definite native
refusal stays distinct. No retry, raw-ID repair, file-reference refresh or auto-unarchive.
Incoming raw numeric media pack IDs remain insufficient for issued p authority.

## Exact App DTOs and operations

Existing inner StickerChoice stays exactly FIVE fields:
`{stickerId,emoji:string|null,format:static|animated|video,width:number|null,height:number|null}`.
Existing safe PackSummary stays FIVE:
`{packId,title,shortName:string|null,count:decimalString|null,installed:boolean|null}`.
No raw document ID/access hash, native flags, affected packs or incoming numeric p.

1. Recent/Favorites `listStickerChoices` outer SEVEN→EIGHT required fields:
`{accountId,source,items,coverage:"prefix",actionContext,previewContext,sendContext,choicePackContext}`.
All four contexts are REQUIRED nullable strings; existing purposes remain distinct.
`choicePackContext` is independently issued from the SAME validated native result,
not a favorite/preview/send token. Its private map covers each retained issued d
with `Option<original issued p>` from that exact native Sticker.pack_id. Missing
association stays None; no numeric/short-name/URL synthesis, joins or refresh.
Pack-origin detail does not acquire a choicePackContext (its parent is already known).

2. `getStickerChoicePack({accountId,stickerId,choicePackContext,sendTarget?})`
returns `StickerPackChoices|null`; the three named inputs are required/non-null.
`sendTarget` has EXACT existing optional getStickerPackChoices shape/validation.
Foreign/unissued d or wrong-purpose/expired context is an error. A genuinely issued
selected d with None association returns top-level JSON null WITHOUT native RPC;
null means association unavailable, never empty/uninstalled pack or completed search.
A mapped p calls existing frozen stickers.pack on THAT original p, then reuses
whole-result validation, safe summary, prefix200, genuine Pack-origin thumbnail/send
proofs and optional original send target. No arbitrary p input on this operation.
Result pack.packId echoes that originally mapped p, not the newly reissued native p;
each returned native document's parent must agree with the actual returned set.
Installed-list getStickerPackChoices remains an independent addressed read path.

3. Fresh detail from EITHER read has outer SEVEN→EIGHT required fields:
`{accountId,pack,items,coverage:"prefix",actionContext:null,previewContext,sendContext,managementContext}`.
The last three contexts are REQUIRED nullable strings. actionContext stays null
(no Pack→favorite permission). managementContext is independent, one-use and only
issued after actual guarded ordinary-pack detail with known installed bool, known
original self, stickers.manage and original source lifetime. Unknown installed,
self/capability absence or registry capacity yields null, not invented permissions.
It privately binds original p, observed installed bool and safe confirmation data;
no existing preview/send/favorite/pack read context authorizes management.

4. `setStickerPackInstalled({accountId,packId,managementContext,installed:boolean})`
returns JSON null on confirmed success. All FOUR fields required; missing/null bool
invalid, false means uninstall, not archive/inverse toggle. Valid context must bind
this exact account/p. An explicitly requested already-observed state is permissible:
native MUST freshly attest the no-op; UI normally offers explicit Install/Remove.
Frozen call is ONLY stickers.install({account_id,pack_id,installed}); Empty is any
object per forward compatibility, not an affected-list or Core event receipt.
Success requires its settled original-run target-state attestation AND final bound
original checks; no installed cache patch, optimistic row update or automatic reread.

## Bounded proof ownership and actual admission

- Two independently purposed registries: choice-pack READ contexts and one-use
  management contexts, EACH max128/fixed5min/no live eviction, collision refused.
  Read registry stores only ≤200 original retained d→Option<p> mappings, bounded
  by existing whole native192KiB envelope; no document payload/file bytes/leases.
  Context expiry is no later than original source expiry (detail never renews it).
  Unknown self leaves new contexts null; captured None never heals within a read.
- Preserve existing whole native4096/192KiB validation BEFORE prefix200/128KiB safe
  projection; summary title/shortName≤4096 UTF8, exact known enum/ID/count semantics.
  Context placeholders count against final envelope. Literal metadata unchanged.
- Both operations use pinned shared FOUR actual jobs, original owner/run/caps/self,
  AccountStorageObservation and narrow real bound final callback. Job deadline60s;
  TTL/deadline/original checks after EVERY await and before proof/result adoption.
  No binding over native await; caller loss/timeout retains actual Life/directory
  until real Host settlement/final metadata work. Native task lifetime is separate.
- Management reuses SAME favorite Controls.writing/RAII guard, no waiting queue.
  Under existing Service.state lock, favorite/manage reject actual send.writing;
  send reciprocally rejects favorite/manage writing. Fixed order state→favorites
  →send; global4/account Busy happens BEFORE consume/invalidation/reservation.
  Complete all fallible owner/context/caps/params validation before mutation; no
  fallible gap after reserve without owned cleanup. See paired admission note.
- At admitted management/favorite mutation, invalidate ALL account public scopes
  and applicable favorite/preview/installed/choice-pack/management/new-send proofs,
  including other packs possibly displaced. Old held reads cannot issue fresh
  authority; new reads reject while writer active. Keep durable receipt journal,
  negative send-owner stamps, pending actual jobs and all composer drafts intact.
  Own writer uses existing Original.control, ignoring ONLY its own read-scope
  revocation; owner/run/caps/self/storage/deadline remain mandatory through finish.
- Invalid input/unsupported capability, stale/conflicting proof and pre-admission
  Busy are distinct existing failures. Trusted definite native refusal stays so;
  lost/malformed/post-dispatch timeout, postread/control/storage uncertainty is
  outcomeUnknown/retrySafe:false. Once admitted proof is consumed even on refusal;
  no reusing old proof, automatic retry, durable outbox, replay grant or frame permit.

## User-visible completion and required evidence

Explicit user Inspect associated pack; null reports unavailable association. Fresh
literal pack detail offers Install/Remove only with managementContext and known bool.
Immutable install confirmation warns: Telegram may archive older installed packs.
Success confirms ONLY selected pack's desired state; never claims actual displaced
identities/count or unchanged other packs. Old observations become readonly; explicit
Read installed packs/fresh detail obtains new authority. No auto-unarchive or retry.
Own soft invalidation must not discard its earned write receipt; hard owner/lifecycle
changes do. Keep unknown send cards and text/reply/file/topic/sticker drafts.

Meaningful cloud tests: Recent/Fav noninstalled genuine p discovery and None/foreign d;
no incoming numeric fallback; independent purpose/full native validation/prefix bounds;
installed true/false/null and fresh true no-op; Archive target success+warning/no list;
BoolFalse/nonobject/lost reply/postread failure unknown; original owner equal-birth,
run/caps/self/TTL/deadline after actual held reads/writes/final callback; four actual
jobs/lost caller/drain; all3 cross-write orderings Busy without consumption; actual
send pre-frame versus management no scope sabotage; old held read/thumb/publication
cannot restore revoked authority; explicit fresh reread; strict eight-field validators,
RU/EN375px keyboard immutable confirmation and no hover/mount automatic IO.

## Native shared admission and public observation revocation

Keep existing finite real method pools/tasks/FD guards; add narrow active writer
records, max4/plugin and1/account, shared by favorite/send/install. Original
Account/client/Catalog/caps/known self/work/method/task state is captured synchronously.
Before reservation/rotation/first await, validate params/caps/type, all actual method
and cross-write capacities and immutable original p/d. Busy consumes/rotates nothing.
Actual record identity remains until true native settlement, including caller loss,
deadline/cancellation and stop/drain; never clear it merely because waiter left.

Separate Catalog hard lifecycle live from a public observation epoch. Install and
favorite admission rotate public epoch and clear entries/index/bytes, preserving
hard live, nonce and increasing receipt sequence; own writer holds original private
TL reference and checks exact writer record, hard Account/client/Catalog/work/caps/
self/ready/deadline at every await. It ignores ONLY its own public revocation, not
lifecycle loss. Full pre/post projection stages privately, never issues public refs.
Send shares negative write exclusion but does not itself rotate public observations.

New native public reads/thumbs reject while actual mutation active. All existing
recent/favorite/pack reads, Batch and thumbnail paths capture public epoch BEFORE
any await; check after RPC/GetMe/admission/download and before Batch.reference/commit,
thread publication and final adoption. A Batch created after an old RPC cannot adopt
the new epoch. Check epoch before accessing revoked used/index entries. Stop/auth/
reconnect hard revocation still defeats all controls; real task sets drain normally.
Already published files are not fabricated deletion/cleanup permission. Preserve
existing full native vector/budget/ordinary association validation and FD safety.

Paired actual evidence additionally covers all3 cross-write orderings, original own
write surviving public revocation, old recent/favorite/pack late callbacks and held
thumbnail queue/download/fsync refusing adoption, original self/hard lifecycle loss,
Archive+exact poststate, actual cancellation/drain and all retained prior gates.
All runtime/tests/build/dependency installation remain in Actions; source-only local
checks. Real accounts/data, power-saver and VPN remain untouched.
