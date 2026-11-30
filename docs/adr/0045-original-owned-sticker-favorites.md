# ADR 0045: original-owned ordinary sticker favorites

Accepted by primary contract/source review, 2026-11-30. Base App63 candidate
`dcbcf1e`; pinned Telethon1.46/layer233. Exactly the native pair and two App
operations below are accepted for implementation, independent review and full
exact-source gates. Counts remain conditional and the whole app is unfinished.

## Existing implementation and exact gaps

`plugins/telegram/telegram_plugin/stickers.py` implements recent/packs/pack; opaque
Catalog receipts retain bounded actual TL Document/InputStickerSet references.
`sticker_thumbs.py` is explicit static native IO. App CoreOperations/DTOs/panels have
NO sticker catalog yet (`BUILD_PLAN.md:2187` also says catalog UI pending).
Therefore this is a first small App catalog, not an extension of an existing pane.
Frozen `schemas/dto/sticker.json` has id/format and optional observations, NO favorite
membership. No invented frozen isFavorite/ext field; IDs are not raw Document IDs.
Receipt keys use full retained TL bytes: two reads can issue different tokens for
one document after file_reference changes. Token inequality cannot prove absence.
Sanitized retained Document drops original premium video metadata; if known premium
targets must remain read-only, retain that observed flag privately with the receipt,
not a guessed false/default or a newly invented frozen field.
No safe App thumbnail source exists; path/thumb_path are NOT WebView authority and
the existing cached-media viewer requires actual History selection. This batch can
offer honest metadata rows, not a visual asset-picker/playback/completed-stickers claim.

## Native pair, unchanged frozen signatures

`stickers.favorites({account_id})->StickersResult` / `stickers.set_favorite`
`({account_id,sticker_id,favorite:boolean})->Empty`, capability `stickers.favorites`.
Locked `pinned-api.tl:1147–1148,2700–2701`, generated messages.py3742/2267 and local
docs `messages.getFavedStickers.md`/`messages.faveSticker.md`: users-only methods.
GetFavedStickersRequest(hash=0) MUST return actual messages.FavedStickers, never
NotModified normalized to[]. Bound complete native vectors<=4096/result192KiB;
strict ordinary Documents, unique actual IDs, pack associations, no partial filtering.
Reuse Batch staging/budgets; masks/custom emoji unsupported, no premium/paid branch.
set resolves ONLY an actually issued original-run `d` receipt into InputDocument;
no raw ID, pack lookup, refreshed reference or send/thumb fallback. Fresh full
favorite observation uses actual Document identity, not public token equality.
Require native `FaveStickerRequest(id=exact,unfave=not favorite)` result `is True`
even for an observed no-op, then fresh hash=0 postread attests desired membership.
False/unexpected results never success; post-dispatch ambiguous/lost/mismatch/final
owner failure is unknown, with sanitized native refusal separate. Never auto retry.
One original account/client/run/caps/self/Catalog identity; receipt issuance must
expire on reconnect/auth replacement too (current Catalog survives reconnect).
Add actual4 nonwaiting pair jobs +nonwaiting account write guard, signal cancel but
retain slot/guard through real settlement; stop invalidates/disconnects/drains them.
Avoid the existing Catalog16-waiter network lock as a new unbounded write queue:
snapshot exact receipt before IO; final guarded Batch commit is a short critical step.

## Exactly two accepted App operations

```ts
listStickerChoices({accountId,source:'recent'|'favorites'}) -> {
  accountId:string; source:'recent'|'favorites';
  items:{stickerId:string;emoji:string|null;format:'static'|'animated'|'video';width:number|null;height:number|null}[];
  coverage:'prefix'; actionContext:string|null;
};
setStickerFavorite({accountId,stickerId,actionContext,favorite:boolean}) -> null;
```

App63→65 only after all required gates. Explicit source recent calls existing native
recent(limit:200); favorites calls new native read; validate whole native response,
project bounded first200/<=128KiB with honest prefix, no End/complete/count claim.
Single128/fixed5min metadata registry binds original owner/run/caps+self, source,
exact issued native receipts+safe preview fingerprints; no storage leases/paths/ext.
Favorites proof permits only explicit Remove(false), since presence is observed.
Recent proof permits only explicit Add(true), NEVER a toggle/false membership claim:
favorite state there is unknown; native pre/postread establishes actual membership.
Add is an explicit desired true operation with unknown prior membership. It does
not assert absence; no additional frozen membership echo is introduced.
Shared App metadata4 jobs +nonwaiting account write, consume proof AFTER admission;
invalidate old proofs/inflight-read adoption at write admission; final original guard.
Account tools “Stickers” with explicit Recent/Favorites/Read/Refresh, local32 rows,
immutable Add/Remove confirmation, previous observation after success/unknown until
explicit reread; no optimistic flip/auto refresh/retry or receipt reuse. Actual pending
client/account lanes survive Close/A→B→A; watch first; RU/EN375 keyboard/drafts intact.
No sending, IO, animation, install/search/pack UI, custom emoji/masks or paid controls.
Gates: actual TL Bool/vector+SDK wire, provenance/reconnect/self/caps, fresh/no-op/
refusal/unknown membership, four held/lost caller/stop drain; App proof expiry/busy/
final owner and no DB writes; Chromium confirm/no-query/no-send/RU375/draft retention.

## Primary clarifications

This is a metadata/favorite-management slice. There is no App thumbnail, sending
or visual sticker picker authority; never reuse History cached-media selection
with a fabricated row or expose native paths as browser sources. No frozen DTO,
SDK or protocol-version amendment is accepted or needed for this slice.

Favoriting an ordinary sticker uses the account's existing ordinary entitlement,
including already observed premium metadata if present. Do not add purchases,
subscription management, premium sending or an entitlement guess. Retain literal
existing native premium observations; no new premium-control branch is required.

All safe preview fields are required and nullable exactly as typed. Source recent
permits only desired true, source favorites only desired false. Action context is
original-owner/run/caps/self-bound and exact to issued native receipts, not raw
Document IDs; consume only after actual nonwaiting write admission. Busy refusal
leaves it usable. Any accepted write admission invalidates older read adoption
and other action proofs for that account. Every success/unknown/definite dispatch
outcome leaves the old observation read-only until an explicit fresh read; no
optimistic membership, automatic refresh, implicit retry or restored proof.

The native task retains the exact issued Document identity and original Catalog
instance/generation. Native fresh favorites membership compares actual Document
identity, never opaque token equality across reads; reference refresh is not a
license to re-resolve an arbitrary raw ID. Catalog/run replacement revokes old
receipts and late Batch commits. Stop signals cancellation but actual tasks/guards
are retained until settlement and drained before owner/client cleanup.

Use the existing shared four App metadata jobs/Life. Bounds are native4096 full
documents/192KiB result and App first200/128KiB safe projection; the UI shows32 at
a time from that one result without native pagination or completeness claims.
Registry128 entries/five-minute fixed lifetime/no live eviction; capacity gives
null actionContext and a read-only view. No paths/ext/raw errors/credential data
or IDs appear in notices. Tests use only isolated synthetic Host/native fixtures.
