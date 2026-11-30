# ADR 0032: cached message search and exact history navigation

Status: primary review accepted for isolated implementation, 2026-11-30.
Promotion depends on complete verification of topic selection43 and global
preferences45; a shared full gate on their exact combined source is sufficient. No database migration, frozen plugin/SDK signature or remote
message-search capability is added.

## Scope and existing implementation

Finish one user scenario: explicitly search saved messages in the selected chat
or topic, then open the exact saved result in ordinary History. Show that this is
local cached history, which may be incomplete. Whole-chat scope includes all its
topics; a selected topic searches only that topic. No cross-account/global
search UI, remote fetch, materialization, receipts, typing or draft changes.

Existing `CoreOperations.search`/`wire::Request::Search` already accepts
`{thread,query,offset,limit,utcOffsetMinutes}` and returns
`{hits:SearchHit[],nextOffset:number|null}`. Core `SearchRequest` uses numeric
u32 offset, default newest order and `Scope::Chat`; zero limit means50, otherwise
the Core caps at200. `search::search(conn,&request)` already joins a caller's
read transaction, or creates its own snapshot. Retain these legacy semantics.
`SearchHit` already projects thread, messageId, signed-i64 sentAt as a decimal
string, snippet and UTF-16 snippetHighlights; it is not a cached Message/rowKey.

The present App bridge validates a thread and later runs a separate unowned
`Search::search`, so exposing it in the UI first requires original-owner read
hardening. `projection::search` currently drops `ParsedQuery.invalid`.
History only exposes latest/refresh/older/newer on App wire; Core's date-based
`jump_to_date` can call Host and approximates a timestamp. Neither is exact cached
message navigation. Core `Page.target:Option<Id>` exists but is not projected.

## App wire: one new operation, total46

Do not add a history-window variant or change the four existing modes. Add only:

```ts
openCachedMessage(params: {
  thread: ThreadKey;
  messageId: string;
  limit: number;
  context?: string | null;
}): Promise<HistoryPage>;
```

`limit` is an integer1..100, UI uses50. `thread` must address an actual non-gone
cached conversation and, when non-null, actual non-gone cached topic. Resolve the
exact stored message ID inside that scope. The target must be present in the
returned real History items, otherwise fail honestly; no empty-success fallback
to Latest, adjacent timestamp, another topic or another account. Actual local
echoes and kept-deleted cache rows may be displayed with their existing states;
this does not turn them into confirmed messages or enable their denied actions.

For a search result, `context` MUST be the search session token that issued it.
It binds the exact original owner, conversation/topic identity and issued target
row, and must still be valid. Missing, expired, foreign or replaced targets fail
with missing/conflict/unavailable as applicable, requiring explicit Search again.
Omitted or null context is a fresh cache-only addressed read; this is a reusable
primitive for future pinned navigation, not permission to adopt an old search
result without its token. The search UI never downgrades to the fresh form after
context failure. No preview or token supplies a rowKey or IO authority.

Add `target?: string|null` to TS HistoryPage, preserving all existing fixture and
consumer literals. Actual native history projections emit `target:page.target`
(null for ordinary pages); missing in old/dev responses is equivalent to null.
`openCachedMessage` success requires a non-null target equal to messageId and
exactly one corresponding actual Message. The existing original-owner History
projection registers its normal ownerContext; no invented ReplySelection,
cached row or borrowed preview context. Generic readers may ignore target.

## Compatible numeric-offset search sessions

Extend the existing search request additively with `context?:string|null`:

* Property omitted: legacy standalone numeric-offset read. Capture a fresh owner
  for this one call, use all existing offset/limit semantics, return context:null.
  It provides no cross-call continuation/selection guarantee and is not used by
  the new UI. Never retroactively interpret its numeric offset as owner proof.
* Property present as null: start a new bounded UI session, require offset0 and
  limit32. Capture original Accounts observation before any thread metadata.
* Property present as a nonempty token: continue that exact session, require its
  next expected numeric offset, limit32, identical thread/query/utcOffsetMinutes.
  Never recapture the current owner by ID as a substitute for the stored owner.

Preserve the missing/null distinction in Rust with an explicit presence helper
or `#[serde(default,deserialize_with=...)]` that wraps a present nullable value.
Plain `Option<Option<String>>` deserialization alone collapses missing and null
and is insufficient. Reject empty/non-string tokens; cap encoded token at4096
bytes. No request adds a mandatory field, changes the numeric offset type, or
renames the existing operation. New UI uses a separate required-context request
type/helper rather than accidentally producing a legacy call.

Return `{hits,nextOffset,context,invalidFilters}`. The first two fields retain
their exact types. Native responses always emit context:string|null and
invalidFilters:string[]; declare these two additive fields optional on the
general TS SearchPage to preserve old fixtures/consumers. The new session UI
requires and validates both, rejects missing/null context on session success,
and never treats an old fixture as an empty authoritative result.

Session pagination is at most8 successful32-row requests and256 issued hits.
No opaque cursor replaces nextOffset. On the eighth page nextOffset is null
even if the cache has more; UI shows its local limit, not an exhaustive end.
At earlier pages validate nextOffset is the expected advancing offset or null.
Keep at most128 sessions with monotonic five-minute absolute expiry; prune on
use/close/revocation, refuse new sessions honestly when capacity is full. Token
state is private in-memory logical context, never durable and never a held
storage lease, DirectoryLifetime, DB snapshot or Host handle. Store exact owner
observation, Target identity, query/zone, nextOffset/page budget, and at most256
issued-message identities (row ID, created_at, messageId, actual topic). Capture
those identities in the same SQL snapshot as the hits. Tokens are unguessable
session identifiers, not filesystem, write, reply or media permissions.

Allow one actual page request per session at a time; an admitted page advances
the session only after successful projection. A concurrent request conflicts.
Lost page response may leave it advanced: require explicit Search again, never
silently rebase a requested offset or replay with a fresh owner. New Search
always starts a new token. Explicitly acknowledge offset pagination is over
successive cache snapshots, not a persistent consistent search snapshot:
concurrent ingest may shift ordering, so UI de-duplicates actual hit scope/ID,
does not claim completeness, and offers explicit Search again. No automatic
background search/retry. Count page budget even when duplicate hits are hidden.

## Query and filter behavior

Do not rewrite Core grammar. Use the current parser for token prefixes, quoted
phrases, symbols, from/media/has/before/after/is:deleted and UTF-16 highlights.
Unknown `key:value` remains literal text. Existing invalid known filters are
ignored by Core and listed in ParsedQuery.invalid; project that list literally
as invalidFilters and show a persistent localized warning naming ignored filters
alongside any results. Do not present ignored filters as applied or turn this
into a new backend syntax rejection. `in:` is ignored in Scope::Chat by current
Core semantics: include each parsed `in:` value in the App ignored-filter
diagnostic (without changing Core grammar), and omit it from advertised chat
search help. No HTML/rich-text interpretation of query, diagnostics or snippets.
Empty/whitespace input clears the UI results and issues no read; a filter-only
valid query remains useful. Query is bounded to4096 UTF-8 bytes in new-session
mode only; legacy text behavior remains unchanged. Preserve exact submitted
query/zone in context, not a separately normalized different search.

## Actual read ownership and Core changes

Reuse the existing bounded App safe-read Service (`pinned::Service`) and its
FOUR actual admitted jobs; add narrowly named cache-search/open jobs rather than
an unbounded standalone bridge `spawn_blocking` or a general framework. Include
metadata capture, binding acquisition, Core work and final projection in the
owned async job through actual settlement after caller loss. Retain its slot
and DirectoryLifetime until all actual blocking closures finish; close refuses
new work and shutdown drains before Core teardown. Storage failure/stop reject
inside real work, not just before queue admission. Context state holds no permit.

For each page reacquire a genuine storage binding from the original observation
before the DB lock; validate original gate and persisted owner plus exact cached
conversation ID/birth/kind and selected topic ID/birth inside the same read
transaction before/after the query and private target capture. New sessions
capture this Target once; continuations compare it. Check again before reply.
Permit offline, stopped/disabled accounts and ghost mode cache reads, without
Host-run/capability requirements; this is local storage authority, not native
RPC authority. Lifecycle/run/reset/inventory invalidation in the mounted UI
still drops its search generation; preferences changes only relabel it. An
unrelated native reconnect must not be used to mint a new owner for an old token.

No Core Search API change is needed: call existing
`ch_core::search::search(conn,&SearchRequest)` inside the owned App transaction
with Scope::Chat and current defaults. Stop using the bridge's separate Search
connection for this path; remove the unused App Search field if no consumers
remain. Keep public Core `Search::search` behavior for its other consumers.

Add one narrow Core History entry point:

```rust
pub async fn open_cached_message_owned(
    &self,
    ck: &ChatKey,
    message_id: &str,
    limit: u32,
    owner: &AccountStorageObservation,
) -> Result<Page>;
```

Construct its internal context from this exact Accounts-issued observation,
checking ck.account_id matches; do not call ctx(ck) to adopt a fresh generation.
Reuse History projection_lease/read/work, actual DB semaphore and stop/drain.
Resolve message and `(sent_at,rowid)` key in ONE snapshot; include the exact
target plus bounded neighbors oldest-first, preserve existing gap barriers and
markers, and set Page.target to the selected ID. Neighbors never cross a gap to
pretend contiguous complete history; a sparse target inside an unresolved gap
still remains visible with truthful boundary markers. moreOlder/moreNewer keep
their ordinary meaning, including known gaps/incomplete history. No Host call,
reference writer, history-state update, gap-fill or ChangeBus publication.

The App worker validates its captured Target and, for search context, issued
row identity against the actual returned target and current projection snapshot
before replying. Reuse `project_reaction_history`'s cache-only reaction/read
lease + normal ownerContext registration, with this worker's actual lifetime
covering it. A new page has actual stored rows; future ordinary message actions
still pass their existing original context, exact row, topic and capability
checks. Search/open does not preauthorize sending, replying, downloading or saving.

## UI and completion checks

Add Search saved messages beside current conversation tools. Explicit Search,
Load more, result snippet/date, honest cache/ignored-filter/error/limit states,
Close and Back to latest; no debug ID input. Watch registration must succeed
before search/open. Editing query, closing, account/run/reset/inventory/thread
change invalidates late responses and reveal/focus state, while actual pending
admission remains occupied until settlement. Matching cache-change events may
mark results as changed and require explicit Search again, without auto-replays.

Opening a hit uses the search scope thread (whole chat stays whole chat even if
the result's actual topic is non-null), never clears parent/topic selection or
rekeys composer state. Replace ordinary History with the owned exact page and
scroll/highlight its real target using DOM focus/keyboard/mobile controls. Keep
search results for Back; Back to latest uses cache-only latest, not Refresh.
Opening/closing panes preserves full-thread text, reply and ready-file captions,
unknown sends, uploads/media jobs, preferences and current topic. No implicit
remote older/newer/gap-fill caused by scrolling the focused result; those remain
explicit existing controls. Snippet highlights validate bounded non-overlapping
UTF-16 spans, including surrogate pairs, without unsafe HTML. New shell/feature
strings and notices have complete RU/EN coverage from the same batch.

Required cloud tests: legacy missing context versus explicit null; actual offset
continuations/query/zone mismatch/budget/expiry/capacity/lost page; original-owner
revocation and equal-birth recreation, conversation/topic/target replacement;
same-snapshot search/row identity/invalid-filter diagnostic; exact target with
equal timestamps, sparse gap and missing/tombstone/local rows; offline/disabled/
ghost and no Host/write/receipt; held metadata/SQL/projection jobs after caller
loss, four-slot refusal, cancelled shutdown and storage failure drain. Meaningful
UI units plus existing Chromium runner cover paging/errors, pending watch,
late account/topic/query/open, UTF-16/literal snippets, ignored filters, exact
real History focus/back, desktop/mobile/keyboard/RU/EN and independent drafts/jobs.
This accepted design permits isolated implementation and source review. Heavy
tests/builds remain in Actions; no local dependency installation or actual data.

## Deliberate boundary

The cached navigation operation can later serve pinned/shared-media previews
only when the addressed message already exists locally. This batch adds no
preview navigation button, remote messages.get materialization or media IO.
Remote preview/download needs its own original-owner hydration, exact-topic
materialization/reference ownership and existing MediaJobs chain review. Do not
fabricate a rowKey or download/save authority from a search/preview result.
