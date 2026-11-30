# ADR 0038: Original-owned mutual chats and user blocking

Status: Accepted by primary review, 2026-11-30.

2026-11-30. The exact three-operation and optional-proof amendment below is accepted.
Inspected candidate native `c1ab8fd` and current integration `03c5876` in
`CH-wt/message-metadata-owned`. No runtime, tests, dependencies, real data or
client/session imports. Native55 and App49 are different inventories, not a
completion percentage. This proposal adds THREE App operations (App52).

## Existing seams and exact native facts

- App `profile_cards.rs::SenderTarget` already resolves genuine History
  ownerContext -> exact confirmed cached message/sender, checks its incarnation
  again after `contacts.info`, and projects safe ProfileSummary. Current
  `ProfileView` intentionally carries NO future action authority (ADR0027).
- `ProfileCard.tsx` / `profileRead.ts` expose own/sender cards; App.tsx account
  tools contain own-profile/settings entries (there is no separate AccountSidebar
  component). ThreadPane owns sender-card selection; Composer is its sibling.
- Frozen `ContactsCommonChatsParams` -> `conversations` has no cursor/count or
  completeness field. Native `user_lists.common` makes one genuine bounded
  GetCommonChats(max_id=0) read. Its group/channel results are a PREFIX.
- Frozen `blocked.list` -> Contact[] + next_cursor is the MAIN user blocklist.
  `blocked_peer` rejects a non-user peer as unsupported for the WHOLE page;
  UserEmpty carries only ID. Native live offset cursor is account/run/mutation
  epoch signed and anchor checked. Short nonempty slices continue, not fake end.
- Frozen `blocked.set` -> Empty is trusted native attestation: fresh exact-user
  preflight, authenticated-self rejection, genuine no-op OR BoolTrue followed by
  exact full-user post-read matching desired state. Never infer state from an
  Empty made up by UI/App, nor invent a Contact.blocked field or ACK/cache write.
  Marker-first native unknown/refusal classification must survive App mapping.

## Accepted exact App surface

1. `listCommonChats({accountId,userContext,limit})`
   - strict required limit1..32, userContext opaque nonempty <=4096 bytes;
     user ID comes ONLY from the stored genuine sender-profile proof.
   - result `{accountId,userId,items:[CommonChatSummary],coverage:'prefix',limit}`.
     Summary `{chatId,kind,title,username,isForum}`; title/username required
     nullable observed text, isForum required nullable bool, kind exactly
     group/channel. No fabricated unread/draft/posting/member fields.
   - NO nextCursor/complete/total. UI says "Up to {limit} common chats; the list
     may be incomplete" even for short/empty results. Profile commonChatsCount,
     when actually present, remains a separate fact. No ingestion/chat creation
     or Open-chat navigation in this batch.

2. `listBlockedUsers({accountId,limit,cursor})`
   - strict required limit1..32, cursor nullable opaque <=4096 bytes.
   - result `{accountId,items:[BlockedUserSummary],nextCursor,userContext}`.
     Summary `{userId,displayName,firstName,lastName,username,isDeleted,isBot}`;
     all except ID required nullable observations, including ID-only UserEmpty.
     No phone/bio/photo/access hash/ext, no guessed name/deleted flag.
   - userContext nullable opaque page proof covering ONLY actual issued IDs.
     It proves observed main-list membership, not a reusable profile/identity
     lookup. App UI labels this "Blocked users", not all native blocked peers.
     Explicit unsupported page has an honest notice, never silent filtering.
   - Original-bound App continuation metadata wraps the native cursor; do not
     let a later initial capture adopt a replacement owner from string IDs.
     UI32 rows/page,8 pages/256 rows, real empty/short continuation, explicit
     review-limit notice if nextCursor remains. Refuse duplicate IDs/cycles and
     malformed/oversized whole results. No unbounded fetch or per-user fanout.

3. `setUserBlocked({accountId,userId,userContext,blocked}) -> null`
   - strict boolean, ID exactly issued in the proof. No arbitrary User ID or
     plugin/method selection. Source can be a sender-profile proof with known
     isBlocked OR actual blocked-list page membership (known true).
   - desired bool must differ from the observed bool; unknown profile state
     cannot authorize a toggle. Profile offers Block/Unblock; a blocked-list row
     offers only Unblock. Native remains final authority for self, unresolved,
     deleted/unavailable and unsupported peers. Do not infer self/permission
     from renderer labels, direction, numeric signs or cached login data.
   - One frozen blocked.set call; accept an object-shaped frozen Empty only
     under the original run/caps, then final original bound target check. No
     optimistic profile/Contact patch, ingestion, invented local success event,
     receipt or history change. `null` confirms the call, not a fresh UI profile.
   - Definite trusted refusal remains ordinary; unknown marker wins over code.
     Any possible-write timeout/decode/lost reply/storage/owner/run/caps/target
     failure is sanitized outcomeUnknown. No automatic retry/replay.

## Additive observation: ProfileView.userContext?

`ProfileView` gains OPTIONAL nullable `userContext:string|null`; old fixtures and
clients without it stay read-only. Existing `getOwnProfile` never grants this
proof. Existing `getSenderProfile` may issue it only in its ACTUAL final original
projection snapshot, from the resolved native user ID and exact SenderTarget.
This accepted ADR explicitly AMENDS ADR0027's no-action-authority observation. A new token is not a borrowed History ownerContext or search token.

The private entry stores original Accounts observation, original run token,
capability Arc, exact user ID, expiry, source target identity, observed blocked
bool|null and consumption state. Do not retain full Profile/bio/phone, binding,
Life, directory lease, snapshot or Host handle. Read-only common-chat access needs
common_chats capability; write access additionally needs blocked and a known
observed bool. Missing capability/unsupported profile/null proof/capacity refuse
buttons honestly; never fall back to renderer IDs or fresh owner recapture.

Blocked page entries store the SAME original controls and bounded issued ID set,
actual list membership=true and optional native following cursor. A page token
may serve both its issued-user proof and its own next-page reference; method,
account, per-page limit, budget and issued ID must all match. It is NOT a native
cursor accepted directly. Proposed combined registry max128 entries, fixed5min,
max32 issued IDs/page; no live eviction. Capacity exhaustion may return a terminal
read-only page with userContext:null. If a genuine next page cannot be represented,
fail the page rather than replace its nextCursor with null. Initial reads remain
explicitly fresh; continuation/proof redemption never captures a new owner.

Continuation is single-use AFTER actual admission; lost page reply requires an
explicit Refresh from start, not native replay. A genuine native next cursor is
wrapped honestly even for an empty/short page. Parent session tracks8/256 budget;
no fabricated terminal page at the review cap. Bound projection128KiB; refuse
excessive literal fields/results instead of silently truncating a different list.

## Actual admission, control and completion

Reuse pinned::Service's actual shared FOUR jobs and real state/close gate, boxed
jobs, actual owned Life/directory, existing cancellation-and-await-same-Host
settlement, and drain BEFORE Core teardown. No separate worker pool/abort timer.
Resolve stored profile/page proof only AFTER actual global admission. Acquire a
small NONWAITING per-user write guard keyed(plugin,accountId,userId) under the
same admission gate; retain it through actual work even after caller loss. This
prevents profile-vs-list duplicate writes. Do not manufacture a ThreadKey/chat ID
just to borrow message action_lock. Busy refusal consumes no proof.

Consume a write proof only after global+per-user admission; no resurrection after
success, unknown, definite refusal or late callback. Invalidate account's blocked
continuations/user-write proofs before possible write dispatch, conservatively
including an eventual native no-op/unknown; other user's old list offsets cannot
remain valid. New explicit reads issue new authority, never reuse a consumed proof.

Capture owner before metadata. Every read and mutation pre/final stage reacquires
ONLY that original genuine binding; no network-held binding. Profile-source jobs
recheck original SenderTarget/message/sender under it; page-source jobs check
original configured owner and page-issued target. Fence storage failure, stop,
run, capability Arc and every required method/parameter capability before/after
await and inside actual metadata callbacks. Final null/Empty completion is a real
bound read, not a last ID-only lookup. No canonical writer is needed here because
these native methods do not ingest or materialize data. Emit only a narrow App
read invalidation if needed, not forged committed Applied.

## UI slice and strict behavior

- Sender ProfileCard adds capability/proof gated "Common chats" and a known-state
  "Block user" / "Unblock user" confirmation. Own cards stay read-only. Display
  account/platform and literal observed name; no raw token/ID debugging in copy.
- App account tools add "Blocked users" when blocked is advertised; active watch,
  enabled/connected original account/caps gate read/action controls. One persistent
  panel with Refresh/Load more/Close, bounded page notice, explicit Unblock confirm.
- Confirmation captures immutable account/user/token/desired bool/name. No toggle
  on merely opening a card/list. A dismissed confirmation sends nothing. No report,
  contact deletion, story blocking, message deletion or navigation side effect.
- After confirmed success: consume authority, show "Action confirmed. Refresh to
  view current blocked state", disable further writes until explicit fresh read.
  After unknown: show "May have completed. Refresh before another action", no
  Retry. Keep old observation identified as old; never flip it from requested bool.
  Fresh initial read on user's deliberate re-open is acceptable as a read; never
  automatically perform it as a mutation completion/recovery callback.
- New common/list/write controllers retain actual pending admission across close/
  reopen, hard invalidation and same-ID selection. Existing profileRead.invalidate
  currently clears busy early: correct this NARROWLY where adding write proofs,
  using a persistent domain pending-write ledger shared by card/list (client-keyed,
  actual pending IDs only, bounded4; no retained sensitive profile payload). One
  visible component closing is not proof actual write settled. Do not resurrect
  an old token when equal IDs/labels return.
- Subscribe before reads/writes. Owner/run/reset/inventory/storage/selection change
  revokes predicates immediately; old success/error cannot replace newer notices.
  Preferences relabel existing trusted notices without work cancellation/reissue.
  Common modal follows its parent profile generation, so Refresh/dispose invalidates
  a held prefix result. Preserve text/reply/caption/Ready/unknown-file/outbox state;
  no Composer/thread keys or selection changes, no merged cross-platform chats.
- RU/EN coverage, semantic colors and375x667 reachable real keyboard/pointer
  confirmation/pager/Close are completion requirements, not later polish.

## Meaningful gate tests and split

App/source: exact profile/list-issued ID only; absent/null/expired/foreign proof;
unknown blocked=false distinction; same-ID/equal-birth owner + sender/row change;
same-connection new run and caps replacement; bounded prefix with no completeness;
non-user unsupported whole page, UserEmpty unknowns; short/empty continuation,
finite cursor budgets/capacity, no eviction/fresh fallback; single-use after true
admission, fifth busy leaves proof; same user card/list no queue; actual native
ignores cancel, caller loss, metadata blocking binding/dir drain and cancelled
shutdown; Empty/malformed/unknown markers/final storage/control loss. Synthetic
real Host only; no fake physical outcome providers or real accounts.

UI/browser: actual emitted optional proof, own/read-only/unknown state; literal
privacy, explicit confirm/cancel and immutable submitted values; old run/account
and close/reopen held write/read; no automatic retry or refresh-on-completion;
explicit new read resets consumed proof, exact platform/account scope; short-page
Load more and cap; preserve draft/reply/Ready/unknown send across panels; RU/EN,
keyboard and375x667 actual controls. Existing profile and six metadata ops regress.

After primary decision: (1) App domain registry/three operations + Host tests,
(2) paired profiles/account panel/controllers/i18n/browser, (3) independent
cross-review, one combined cloud gate. Native candidate55 must pass that exact
batch. No plugin/schema/MAX expansion and no claim native55 means finished UI.

## Primary self-identity decision

No additional ProfileSummary.isSelf or guessed renderer eligibility field is added.
`userContext` may issue for a sender profile only when the SAME original Host
account run has a valid authenticated `AccountInfo.me.id`, distinct from the exact
resolved sender user ID. Original Running/Connected control and capability identity
are checked around capture/issuance. A self sender or unknown current-run self
identity receives null/absent proof, so neither Common chats nor Block/Unblock is
exposed there. Own profile remains read-only. Do not use names, message direction,
author-provided IDs, or persisted AccountRow.me_user_id alone for this decision.
No unsolicited getOwnProfile or native identity fanout is added.

Retain only the authenticated self ID as part of the original private proof, then
verify that same original run still reports that identity before/after awaits and
inside final bound callbacks. Changed or missing identity revokes proof; no fresh
owner substitution or optimistic capability guess. Host start/restart clears old
run identity, and the native adapter independently rejects self before any write.

Blocked-list browsing works without known self identity, but its action proof is
null and its rows remain read-only. A returned blocked self row, when identity is
known, is a malformed whole result, never silently filtered or given an Unblock
control. The list page token may represent multiple issued users, but any possible
mutation revokes account-wide old blocked continuations/write authority before
dispatch; explicit new reads are required before more writes. Profile/list writes
share the same real nonwaiting per-user admission. Read-only common information
never becomes a cached conversation or a navigation target in this batch.

The paired UI presentation note is implementation guidance: an inline Common
chats prefix/confirmation within the existing profile dialog and a persistent
account-level Blocked users panel, without nested native dialogs. All facts and
confirmation names remain literal. Native Telegram contact editing/lookup are a
separate following implementation and do not expand these three App operations.
