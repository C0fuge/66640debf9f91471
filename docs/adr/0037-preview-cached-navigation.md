# ADR 0037: Preview navigation to an original cached message

Status: Accepted by primary review, 2026-11-30.

Source `message-actions-owned` at `60f09f6`. Same49 operations and plugin schema.
The strict original-bound context option below is selected; the weaker fresh-read
alternative is not an allowed fallback for preview navigation.

## What already works

* `app/ui/src/core/index.ts:343` exposes `openCachedMessage({thread,messageId,
  limit,context?})`. The exact owned cache path in
  `crates/ch-app/src/cache_search.rs:151-190` resolves a genuine row, checks its
  identity again during projection, registers a fresh real History ownerContext,
  and fails missing targets. `crates/ch-core/src/history/cached.rs:14` does not
  call Host, ingest, fill gaps, write state or send receipts. Use limit50.
* `ThreadPane.tsx:98,223-231` already has shared navigation generation,
  `showCachedMessage`, real target focus/highlight, cache-only Back to latest and
  suppression of automatic Older while focused. Preserve these paths, including
  the search token requirement; a preview must never borrow a search token.
* Pinned/media previews are **not partially ingested**. `pinned.rs:58,200-205`
  and `shared_media.rs:41-46` only project safe native metadata. Their actual
  PinnedPreview (`core/index.ts:204`) contains neither rowKey nor owner context.
  Existing partial Topic ingestion cannot materialize messages or media refs.

## The precise proof gap and recommended bounded batch

Omitted/null open context intentionally starts a FRESH addressed cache read
(`cache_search.rs:155`). This is sufficient for an explicitly fresh attempt
labelled “Open saved message”, with honest not-cached failure. It cannot prove
that an old preview belongs to the account/chat/message generation captured by
that new call: equal-ID owner replacement before job start may adopt the new
owner. Nor can the current DTO tell the UI which native previews are cached.
UI watchers reduce races but cannot repair this server-side provenance gap.

For the stronger requirement “enable only after an actual cache row is bound”,
recommend a small additive preview observation, **not another App operation**:

* Proposed `PinnedPreview.cachedContext?: string|null`: absent/explicit null
  means no attested cached target and exposes no Open button. A nonempty bounded
  opaque string means this exact page issued this exact message as cache-bound.
  The same page token can be repeated on its cached items; do not allocate one
  registry entry per item. Old/dev fixtures remain safe with the field absent.
* During the existing original-owner projection snapshot, look up at most32
  actual rows in the captured conversation, matching message ID and **exact**
  observed topic, excluding scheduled/local-only substitutes. Keep original
  owner, conversation/topic identity, and actual row ID/birth/topic in a bounded
  issued-ID set. Uncached or mismatched hits remain ordinary previews/null.
  No writes, remote hydration, reference repair or invented Message fields.
* Register one private preview context per page with the same bounded logical
  context policy as search (shared max128 contexts, fixed five-minute expiry,
  max32 issued IDs/page, no storage lease/snapshot/directory lifetime retained).
  Refuse context issuance honestly on capacity failure; never downgrade a bound
  Open into a fresh read. Retain original run cancellation identity for preview
  revocation; no recapture from equal string IDs after run/account replacement.
  This is a preview variant of the existing cache-context registry, not a fake
  search query/session or reused native pagination cursor.
* `openCachedMessage.context` resolves either genuine search or preview context.
  Both keep original owner/Target/issued-row checks and real owned job drain.
  Search-specific query/offset behavior remains unchanged. The returned History
  alone supplies its normal ownerContext and subsequent action authority.
  Define exact optional-field validation/expiry behavior in the accepted ADR
  before code. If primary explicitly chooses the weaker fresh-read meaning,
  the additive proof work can instead be omitted and uncached status learned
  only from the user's explicit Open attempt; do not claim pre-known availability.

## Small shared UI connection

Add one parent-owned callback from SelectedThread to both panels. Panels pass
only the currently issued preview ID/topic/context plus a session-current
predicate. Parent captures the existing selected `thread`; previews cannot
request another account, chat or topic. Whole chat stays whole chat even for a
topic hit; selected topic must match. No topic-picker selection or composer key
changes. Validate `validCachedHistory`, exact target and actual target topic.

Use the existing `beginNavigation`/`showCachedMessage` path, one actual pending
preview-open admission shared across both panels, and generation checks covering
all explicit History intents (Back/Refresh/Older/gap/search open). A newer intent
invalidates adoption, not actual settlement. A late failure cannot overwrite a
newer notice. Modal Close, query/kind/Refresh, hard account/run/reset/inventory/
storage/topic invalidation and disposal revoke its predicate; closing/reopening
does not release actual pending admission. Preferences only relabel/restyle.

On validated success, close the originating modal and adopt/focus the real page
in the same parent update so a live modal cannot trap the target's DOM focus.
On failure keep the panel, page, query, drafts and current reveal state; show a
localized “not saved here”/expired/unavailable error. No automatic Retry/Refresh,
Latest fallback, RPC materialization or download. A newly cached row becomes
eligible only after an explicit new preview page. Text/media previews never
become Message/ReplySelection; reveal state never transfers to History.

Pinned needs the same real watch-before-read/open and actual pending retention
as shared media/search: current `pinnedPages.invalidate()` clears busy, and
PinnedPanel has no direct registered watch. Address those narrowly when enabling
navigation. Reset caption/attachment reveal keys on real page refresh/hard scope
invalidation; an Open busy rerender/failure alone must not reveal/hide content.

## Completion checks

Native: mixed cached/uncached page, exact whole/topic bindings, equal-ID account/
conversation/topic/row replacement, absent/expired/foreign context, run revocation,
registry bound, scheduled/deleted states, no Host/writes/receipts, actual four-job
admission and caller-loss/shutdown drain. Keep existing search-token tests.

Existing Chromium runner: both panels open an actual cached row distinct from
preview text; missing/disabled Open for uncached/old fixture; both scopes remain
selected; genuine History target focus + Back; held Open → Close/reopen or newer
Back/Refresh/search/account change; unknown file send/job plus text/reply/caption
survive; spoiler conceal/reveal isolation; EN/RU, keyboard and375×667 controls.
Media IO/viewer/download/save remains a separate batch through real MediaJobs.

## Primary decisions

The only additive wire observation is optional nullable `PinnedPreview.cachedContext`.
No separate topicId is required: its opaque issued entry stores the exact original
message topic, and the final actual target must match it in the guarded read.
The UI selects the existing parent thread and passes only issued messageId/context.
Old or uncached previews with absent/null proof remain preview-only. The existing
fresh cache-open mode stays compatible for its prior callers but is never used as
a preview fallback. At most32 rows receive proof on one page; further actual previews
remain visible with null/absent proof. A full128-context registry must not evict live
authority or cause a fresh-owner fallback. Preserve search's existing32×8 budgets.
Original run and handshake/capability identity also fence issuance and redemption.
No storage binding, directory lease, worker permit or database snapshot is retained
in a context; actual read work acquires only the original genuine binding.

Implement pinned watch/busy corrections only as needed for this feature, retaining
actual admission until settlement and rejecting stale successes/errors by epoch.
Existing media search and native pins results remain non-ingested preview data.
No media viewer/IO/download/save or remote history loading is claimed by this ADR.
