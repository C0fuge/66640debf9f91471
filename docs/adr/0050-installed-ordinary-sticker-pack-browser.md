# ADR 0050: Explicit installed ordinary sticker-pack browsing

Accepted by primary, 2026-11-30. Isolated successor to the still-unverified App71/
TG68 sticker batch; no dependency or this feature is production before full gates.
Use existing native stickers.packs and stickers.pack, both base stickers capability.
No frozen schema/SDK/capability/API version change or new native method is accepted.

## Exact two App reads

listInstalledStickerPacks({accountId}) -> exactly FOUR required outer fields:
{accountId,items,coverage:'prefix',packContext:string|null}.
PackSummary exactly FIVE fields: {packId,title,shortName,count,installed}.
packId is the opaque native pack receipt, title literal possibly empty, shortName
nullable literal, count nullable canonical u64 decimal, installed nullable boolean.
Only actual ordinary kind='stickers' is supported. Strip private paths/extensions,
access hashes and all other fields; never manufacture observed count/installed.
Full native vector <=4096/192KiB is validated before prefix200/128KiB App projection.
UI Show more adds local32 only. No total/native pagination/completeness claim.

getStickerPackChoices({accountId,packId,packContext,sendTarget?}) -> exactly SEVEN
required outer fields: {accountId,pack,items,coverage:'prefix',actionContext:null,
previewContext:string|null,sendContext:string|null}. pack is the safe summary.
Each choice keeps the existing FIVE fields. Whole-vector validation precedes
prefix200/local32 display; independent nullable preview/send proofs use genuine
pack origin, never a Recent/Favorites label or fabricated membership.
Existing Recent/Favorites shapes stay exact. No favorite controls in this slice.
Present sendTarget uses ADR49 exact same-account thread/required-nullable genuine
History reply, captured before native read and rechecked after all work. Absent
target always yields null sendContext. No eager/native send occurs in either read.

## Original pack and document ownership

Reusable read-only packContext is independent128/fixed5min/no live eviction, bound
to actual original owner/run/caps/known self and exact issued pack receipts/summaries.
Unknown self/capacity yields null; no replacement owner/run/receipt healing. It
permits only addressed pack reading, never preview/favorite/send/install authority.
Native detail is attestation of the exact original resolved InputStickerSetID ID/
access hash. A returned reissued p token is not joined by raw ID/title/shortName:
echo original requested packId in summary, and grant nothing from a new p token.
Validate pack/doc linkage where actually represented. Empty/NotModified/foreign/
duplicate/oversize malformed suffix fails whole. List-time installed observation
never overwrites detail's own actual installed observation after external changes.

Detail may issue independent preview and one-use target-bound send contexts for
actual returned d receipts with existing original ownership/TTL/scope rules. Use
an internal genuine Pack origin or narrow sibling proof; source metadata grants
no favorite permission. Keep ADR48 shared two viewers/four IO and ADR49 actual
one-attempt/negative incarnation fences. No fake History row or filesystem source.

Use existing shared FOUR actual App metadata jobs and real Life/Directory through
Host settlement and final bound projection, including lost caller and shutdown.
No account binding across RPC. Original control/deadline before/after every await;
read failures are ordinary, never mutation outcomeUnknown, and no partial adoption.

## Required native read-lifetime prerequisite

Wrap existing packs/pack with one nonwaiting actual read/account ID and four actual
jobs/plugin, independent from existing finite thumbnail/send pools. Capture exact
original Account/client/Catalog/caps/known self/work before first await; resolve
issued original pack receipt synchronously, then use that exact immutable native
reference through the call. Do not resolve a current replacement after preflight.
Fresh full native GetMe and original control surround native RPC and final Catalog
commit. Existing Catalog16 finite limit may remain internal; outer work does not
promise its stronger ownership was already present. No new pack/document authority
from a bare numeric ID or stale callback. No retry, second RPC or raw-ID lookup.

Fixed registry deadline; shield actual owned job, cancellation signal without slot
release until true settlement. Stop/reconnect/auth revoke and disconnect/drain actual
reads even when RPC ignores cancellation or a drain waiter disappears. Preserve
complete existing native pack/order/document/association/budget validation. Refactor
only the narrowly necessary exact-reference helper; leave recent/favorite native
behavior intact except separately reviewed prerequisites already in the parent.

## UI and gates

Account tools explicitly Read installed packs -> Open pack; composer may capture
its immutable sendTarget and use the same separate Send confirmation/receipts.
No IO on focus/scroll/local paging/locale. One selected static preview only, no
thumbnail grid/autoload/animation/install/uninstall/edit/arbitrary pack URL entry.
No favorite membership inferred. Preserve thread/topic/reply/text/caption/files/
jobs/outbox and unknown send identities. Source/caps/owner/reset/close invalidate
live proofs and late adoption, without reinterpreting descriptive historical receipts.
RU/EN375, keyboard/focus, long literal pack/destination titles and proper hit areas.

Cloud evidence: strict outer/inner/null/large u64; malformed hidden suffix, exact p
reissue and installation observation changes; independent purpose/capacity/TTL;
actual owner/run/self/caps/target/reply revocation through held metadata/native reads,
caller loss/drain/four jobs, no receipt healing; genuine returned d preview/send
without recent/favorite reads; real Chromium explicit/no-autoIO/paging/source/late/
account-switch/RU375/draft preservation; full native/UI/workspace/WebKit gates.
No local runtime/build/tests/dependency install or real accounts. Source-only
intermediate checks; all execution remains in Actions.

Cold receipt-history enumeration is a separate pending amendment, not silently
included here or claimed complete by installed-pack browsing.
