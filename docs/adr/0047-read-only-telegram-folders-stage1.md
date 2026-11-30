# ADR 0047: Read-only Telegram folder definitions and cached membership

Accepted by primary, 2026-11-30. Extends ADR0046; all runtime evidence still needs
cloud CI. Exactly one native method (folders.list) and three App operations below.
No folder writes, peer hydration, dynamic-state inference or extra protocol fields.

## Native definitions

Use the actual initialized API major1/minor>=3 gate for folders and folders.matching;
older/invalid cores refuse direct calls before IO. Explicitly disable folder mutation
subcapabilities. One GetDialogFilters returns ordered, complete definitions, not a
chat roster. Validate the entire response before returning or publishing anything.
Bounds:128 definitions,4096 peers per vector,16384 aggregate peer references and
1MiB encoded result. Strict known constructors, canonical unique IDs and source
order. Resolve InputPeerSelf through original current client GetMe where necessary;
never guess an account's own peer. Original account/run/client/caps/self checks
surround awaits, with bounded actual jobs that survive canceled callers and drain.

Default is exactly id0/kind=default/matching=telegram/title=""/is_shared=false,
at its observed native position; no rules or members. Ordinary custom is known
not shared; chatlist keeps is_shared=null (no inferred joining or editing rights).
Include peers union pin peers; preserve pin order, exclusions win. Map only exact
existing FolderRules categories and flags. Unknown constructors/unsupported
semantics reject the whole read rather than omit a definition or invent rules.
Titles are literal text: unsupported formatting entities, especially spoilers,
must reject rather than expose hidden text. Empty or supported custom-emoji-only
entities may preserve their literal text; do not add entity fields or render markup.
Failure leaves prior local definitions intact. No automatic retry or fanout.

## Exactly three App operations

```ts
type FolderSummary={folderId:string;title:string;emoticon:string|null;
  position:string|null;kind:string;matching:string;isShared:boolean|null};
type FolderCacheView={accountId:string;context:string|null;
  status:'cached'|'refreshed';items:FolderSummary[]};
listChatFolders({accountId}) -> FolderCacheView;
refreshChatFolders({accountId,context:string}) -> FolderCacheView;
listFolderChats({accountId,folderId,context:string,query:string}) -> {
  accountId:string;folderId:string;context:string;query:string;
  items:{chat:ChatSummary;folderPinned:boolean}[];
  stats:{known:string;unknown:string;missingExplicit:string};truncated:boolean;
};
```

All fields required; position/stats are canonical unsigned decimals (position may
be null). Existing listChats remains unchanged. Unknown kind/matching is preserved
literal unsupported data, never a default matcher. Lists:128 definitions,4KiB
title,256B emoticon,256KiB summaries; enforce complete definition/vector bounds
before projection. No raw refs, rules, ext, tokens or paths rendered as labels.

Offline list is cached, even an empty database. Reusable read-only context binds
actual AccountStorageObservation and canonical definition revision (all folder
fields/rules plus source=folder pairs).128 entries, no live eviction; equivalent
revision may reuse, exhausted registry yields null/read-only. It grants no native
freshness or mutation permission. Resolve owner and revision in the SAME SQLite
snapshot as membership/stats/query; timestamps are not ownership generations.

Refresh captures original owner, context/revision, run/caps/self before native IO;
requires folders and folders.matching. Use the Core writer and a narrow
apply_folders_snapshot_owned operation, checking original owner/run and expected
revision before commit, with actual committed bus delivery. Preserve chat/local
membership sources. No raw App read-connection writes, stale overwrite or owner
fallback. Share four actual jobs/Life, finite deadline and drain after caller loss.
Only successful guarded native read+commit returns refreshed; ordinary later cache
reads conservatively return cached. No new persisted freshness marker is required.

## Partial local matching and UI

Observed Telegram Default0 routes existing nonarchived Inbox at native position.
Absent Default gets a UI-local Inbox fallback only; Archive remains separate.
Custom/chatlist: explicit exclusion first, then source=folder include or pin wins,
including archived chats. Nonexplicit cached candidates are unknown if ANY include
category is enabled; with none, excluded. Never infer category/mute/read/contact
truth from legacy defaults or join source=chat/local into Telegram membership.
MissingExplicit counts unique nonexcluded include/pin IDs without a usable cached
conversation. Generic explicit evidence retains the deduplicated three-source
union; generic definitions requiring unsupported dynamic predicates reject the
scoped membership read with a clear unsupported result, never guess or rewrite.
Cross-account hub folder UI is outside this account-scoped stage.
Generic pins order existing union members only; they do not add new members.
Explicit excludes apply before counts. A generic union containing foreign-account
references is unsupported in this stage; never drop them and report a false empty
or apparently complete account-scoped result.

Stats precede query/prefix, atomically in one snapshot. Query<=4KiB uses existing
local title/preview semantics;<=200 known matches/1MiB with truthful truncated,
no remote totals or cursor. Sort native folder pins then cached conversation order;
folderPinned does not overwrite ChatSummary.pinned. Unknowns are cached candidates,
not all possible remote chats. Empty/unknown/missing are distinct UI states.

Keep full listChats reconciliation independent; never pass folder subsets through
onSnapshot/App.reconcile. Filter/query changes preserve selected chat/topic, drafts,
file/outbox/jobs; deleted folder resets ONLY filter to local Inbox. Watch before
initial read; account/reset invalidates contexts; retained actual pending lanes
prevent queued work on close/reopen. Cache changes may trigger LOCAL reads only,
native refresh is explicit. RU/EN,375px, keyboard/focus and partial counts required.

Writer clarification: the expected old revision is a compare-and-swap precondition
checked inside the transaction BEFORE replacement. Afterwards verify the exact new
materialized revision and repeat original owner/run/caps/self checks immediately
before commit; do not compare intentionally replaced rows to the old revision.

App watch clarification: committed FoldersSynced maps to the narrow App-only
CoreChange {kind:'folders',accountId}, not a generic account lifecycle change.
This adds no protocol/SDK event or operation. Lifecycle account changes remain
hard fences. Folder changes schedule/coalesce LOCAL cached reads, including offline
and capabilities=false; own refresh events must not discard its guarded response,
and an older cached reply cannot overwrite a newer accepted refresh view.

## Gates

Cloud tests cover API1.2/1.3 gates; exact TL constructors/default order/absent or
duplicate Default; whole-response limits/malformed suffix/title spoilers; native
ownership/cancellation; actual writer stale revision/rollback/source preservation;
explicit precedence/archive/unknown/missing/pins/query/truncation and snapshot
atomicity; equal-birth owner replacement and lost refresh caller; UI stale replies,
selected outside filter, capability changes, empty/default/local fallback and375px.
No local runtime/build/dependency/test execution and no real accounts or databases.
