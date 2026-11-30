# ADR 0053: Explicit search for ordinary sticker packs

Accepted by primary, 2026-11-30. One additional App read after ADR0052 (candidate77)
and ONE existing frozen native stickers.search (candidate70). Combine with isolated
pack-management batch for one coherent full gate; its App74 dependency must first
pass. API1.3/schema15, inner StickerChoice5/PackSummary5 and detail8 remain unchanged.
No animation, frozen method/SDK/version/result/capability amendment or DB mutation.

## Exact native mapping and original read ownership

stickers.search({account_id,query,limit?})->PacksResult requires stickers.search.
Literal query is nonempty UTF8<=8192bytes, no trim/normalize; optional omitted/null
limit defaults200, explicit integer1..200 (bool invalid). Empty/invalid UTF8/oversize
or wrong owner refuses before dispatch. ONE SearchStickerSetsRequest(q=query,hash=0,
exclude_featured=False) -> complete FoundStickerSets. Native API supplies NO cursor,
offset, limit or total. NotModified without an exact prior snapshot is not empty.
Do not substitute document-search SearchStickers/GetStickers or emoji suggestions.

Validate the full response BEFORE requested local prefix: vector<=4096, aggregate
covered/document/keyword/association work and existing192KiB wire/reference budgets.
Support actual Covered/MultiCovered/FullCovered/NoCovered; validate every nested
variant/ordinary set/link/duplicate identity and hidden suffix. Unknown/malformed/
contradictory/oversize fails whole. Issue ONLY p from exact ordinary set id/hash;
cover documents grant no d/preview/send authority. Native installed_date determines
actual installed bool; never force true because result is featured/searched.
Full later pack-detail read remains required for document permissions.

Reuse actual pack-read pool1/account+4/plugin, no waiting queue; read guard captures
exact Account/client/Catalog/public epoch/caps/known self/method/query beforefirst
await. Require the actual frozen method capability (search for search; base stickers
for pack reads), not a fabricated registry gate. Fresh full GetMe and original
checks surround RPC/Batch epoch final commit. Unknown self does not heal midway.
Admitted favorite/manage mutation revokes old query epoch and blocks new reads until
actual writer settlement; send keeps its existing separate observation semantics.
Keep actual shielded task through timeout/caller loss/stop/disconnect/drain. No
retry, raw-ID/short-name repair, method fanout, arbitrary URL open or file download.

## Exact one App operation and shared purpose-issued pack receipt

searchStickerPacks({accountId,query}) -> exactly FIVE required outer fields:
{accountId,query,items:PackSummary[],coverage:'prefix',packContext:string|null}.
Query echo is EXACT literal. PackSummary five fields unchanged; whole native4096/
192KiB validation precedes prefix200 and final128KiB. No installed/completeness/
server pagination/total claim. Query is transient, never logged or persisted.
Read uses existing pinned4 actual jobs/Life/Directory, original Accounts observation,
run/caps/self/scope/deadline and final real bound projection; no binding over RPC.

Installed/search contexts share EXISTING registry<=128 TOTAL/fixed5min/no live
eviction. Tag installed vs search and original literal query privately, with exact
issued p/safe summaries/original owner/run/caps/self/scope. Capacity/unknown self or
missing actual pack-detail capability yields nullable packContext, not new authority.
No separate128 search registry or source relabeling. Wrong-purpose, expired, oldquery
or revoked context refuses; no current-source replacement heals an old result.
Existing getStickerPackChoices accepts a genuinely issued search packContext without
new params or fake installed-list membership, and echoes originally requested p.
Its existing detail8/independent preview/optional target-bound send/management proofs
inherit original search expiry; fresh detail never renews the source TTL.

## Explicit UI and required cloud gates

One explicit Search packs form in the existing genuine pack browser; query entry,
focus/mount/locale/selection/local paging do NO IO. Only deliberate submit searches;
Open reads exact selected result p through original search context. Source/query
switch invalidates old selection, previews and confirmation; late A->B->A callbacks
cannot adopt. Installed refresh is separate; never insert search rows into installed.
Prefix local32 Show more only, no invented total/native continuation. Child detail
keeps exact immutable composer target/reply; no fake Recent/Favorites or account
send. Explicit detail/preview/send/install/remove reuse ADR0050/0052 and preserve
all drafts/files/replies/unresolved send identities. Management/favorite admission
revokes all old contexts; explicit new search/list required, no automatic reread.

Meaningful cloud evidence: real TL BinaryReader+SDK/method cap and exact query/hash0/
False/null-limit; allfour covered variants and hidden malformed suffix/NotModified/
duplicate/budgets; no d from covers; actual noninstalled p->detail->preview/send/
management without Recent/Fav; inherited TTL/shared128 total/original owner/run/
caps/self/source/held query and final callback; actual4 work slots/lostcaller/drain;
real Chromium explicit no-autoIO, original-source query replacement A->B->A, literal
RU/EN375 query/title/actions/keyboard/focus and preserved drafts/unknown receipts.
All prior full gates remain; source-only local checks, Actions executes runtime.

Animation is a later separately reviewed owned-resource/codec/renderer contract.
Current WebKit VP8 smoke does NOT prove Telegram VP9+alpha playback, and static
image purpose cannot carry gzip TGS/Bodymovin. Preserve those honest boundaries.
