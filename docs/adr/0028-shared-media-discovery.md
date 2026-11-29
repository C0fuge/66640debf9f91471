# ADR 0028: bounded shared-media discovery

Status: primary review accepted for isolated implementation, 2026-11-30.
Depends on complete ADR0027 verification. Profile/media/member layers may share
one full gate; every layer and artifact must pass before any promotion.
This adds discovery previews;
remote media opening/download/save and history navigation remain separate work.
No frozen plugin API, schema, migration or capability change is required.

Add exactly one App read, bringing CoreOperations from39 to40:
`searchMedia({thread,kind,query,limit,cursor})`. Thread is the existing ThreadKey.
Kind is exactly one frozen MediaSearchKind: photo/video/music/voice/document/link/
gif/round. Query is required nullable text, at most8192 UTF-8 bytes, passed literally
without trimming; null and empty string are distinct. Limit is1..100; cursor is
required nullable opaque nonempty text, at most4096 bytes. No UI-supplied native
user, paths, cached row IDs or History authority are accepted.

Return `{thread,kind,query,items:PinnedPreview[],nextCursor:string|null}`. Reuse the
existing safe preview fields and nullability; the echo identifies the exact
query/filter/thread, not future authority. Strip all paths/thumbs/ext/hashes.
Preserve signed i64 decimal timestamps, unsigned u64 decimal byte sizes and safe
JS dimensions/entity ranges. Refuse foreign/duplicate IDs, unknown direction,
wrong explicit topic and malformed cursor/results rather than fabricating empty
success. Ordinary link hits may have only text/entities, not an attachment.

Call only frozen media.search with exact media.search capability. A true
capability means its frozen default six kinds (photo/video/music/voice/document/
link), as does an object with omitted/null kinds. Explicit kinds[] supports none;
otherwise only explicitly listed known kinds are allowed. Do not infer gif/round
from media.download or generic truthiness. The inventory's advertised parameter
object reaches the UI unchanged; unknown kind values do not invent support.

Reuse the actual ADR0026/27 owned-read service and its shared four-job pool.
Capture original Accounts observation before other metadata/network work, then
original Host run/capability Arc. Require exact current chat/topic identity under
a short original metadata lease. No lease crosses RPC. After RPC reacquire only
the original binding, recheck destination and project bounded safe metadata;
recheck original owner/run/capability before return. Caller loss retains actual
Host waiter, permit and directory; shutdown requests cancellation, awaits actual
RPC settlement and drains metadata before Core teardown. No cache/reference/
profile/folder/outbox write, receipt or typing. Ghost permits this read. Factoring
the existing preview projection into a small common helper is allowed; no generic
job framework or unrelated refactor is needed.

UI adds a capability-gated Shared media entry for this conversation/topic.
Only advertised kinds appear. Query stays local until explicit Search; editing
query or changing kind invalidates pending results and clears old cursor/state.
Empty UI input submits null. Search, Refresh and Load more are explicit; never
change drafts, reply selection or selected file. Show account/platform/chat
context, never debug IDs, tokens, cursors or paths. List safe caption/sender/time/
attachment metadata as literal rich text, with explicit spoiler reveal reset on
scope, result and metadata changes. No thumbnail IO or cached-message controls.
Do not manufacture rowKey/ownerContext or enable current message/media actions.

Register the actual account/reset/inventory watch before initial/manual reads;
pending/failed watches cannot issue RPCs. Account/run, thread/topic, query/kind,
close and target changes invalidate late replies. Require explicit refresh after
invalidation; no automatic polling. Prevent duplicate active panel requests.
Use32-item pages and a maximum eight pages/256 visible previews. A short or empty
page carrying a new cursor is not exhaustion; detect repeated cursors and enforce
the review budget. Distinguish not loaded/error, successful empty, server end and
local review cap. Controls and long content fit mobile and keyboard/dialog usage.

Native tests cover exact params/default/explicit capability kinds, original owner/
run/replacement, strict scope/data, no writes/receipts, shared actual four-job
admission and drain. UI unit/browser tests cover filters/query/cursor/watch failure,
late generations, empty/error/cap, spoilers, drafts and desktop/mobile. Plugin
SearchRequest constructors/filter mapping and run-bound cursor are tested against
locked Telethon1.46/layer233. Whole dependency/Rust/browser gates stay in Actions;
no local heavy build, real account/session/data or system power/VPN changes.

## Candidate integration review

Three isolated builders supplied native Telegram, Rust App and UI code. Cross-
reviews confirmed locked constructors/filters, literal run-bound cursors, typed
capability defaults, exact safe projection and actual shared job drain. UI review
caught two issues before gate: caption-spoiler reveal surviving a refreshed result
and mixed nonstring capability lists producing controls Rust would reject. Both
are corrected, with same-result refresh/text/entity regressions and malformed-cap
unit/browser coverage. New remote previews still do not supply cached row or file
permission. Only static checks ran locally; complete dependency/browser/Rust and
artifact checks remain prerequisites for promotion.

## Combined verification

Integrated source93b37ab/public679fdc2 passed Verify46324321750: workspace685,
private native portal/no-default/strict Clippy/fake integrations/builds and
conformance145/0/71, UI127 SDK89 fake9 MAX272 Telegram497 and eight Chromium
scenarios. Exact571 sources matched. Downloaded actual executable ELF archive,
summaries and36 compared screenshots checked; desktop/mobile new panels inspected.
This accepts this layer's scoped checkpoint, not whole-application readiness.
