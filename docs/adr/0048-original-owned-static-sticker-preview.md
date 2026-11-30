# ADR 0048: One explicit original-owned static sticker preview

Accepted by primary, 2026-11-30. Isolated successor to the App68 folder candidate;
neither its dependencies nor this feature is production before full cloud gates.
This is one selected static thumbnail, not a grid, animation, main sticker file,
sending, pack management, custom emoji or a premium purchase branch.

## Exact App/UI change, no frozen/native API expansion

Keep each StickerChoice's FIVE fields unchanged. listStickerChoices gains REQUIRED
nullable previewContext beside actionContext: exactly SIX outer fields. Update App,
strict UI validators, all fixtures and wire tests atomically. Either token may be
null independently. Neither token is membership, freshness or the other purpose.

Exactly one new App read (candidate69 after folder68 passes):
openStickerThumbnail({accountId,stickerId,previewContext:string}) returns the
existing CachedMediaDescriptor, with kind=image, MIME image/jpeg|image/png|image/webp,
canonical positive byteLength<=2097152. Reuse closeCachedMedia. No path/URL/file
handle/dimensions/ext/raw native references in this response or renderer requests.
No frozen schema, SDK, new capability or binary-image IPC widening is authorized.

Issue an independent reusable read-only proof,128 entries/fixed5min/no live eviction,
bound to actual original AccountStorageObservation, Host run/caps/current known self,
source and exact issued native document receipts/five-field previews. Issue only
when actual base stickers capability permits thumb reads, even without favorites.
Unknown self/context capacity yields null, never healed permission. Do not borrow
favorite action proof, raw document ID, History context or a refreshed receipt.
Favorite proof/desired-state behavior stays exact. Read-only preview proof never
authorizes mutation; UI invalidates displayed preview on favorite write admission.
List replies retain existing write-scope stale adoption guards and full-vector bounds.

## Actual App file/session ownership

Use the existing shared FOUR actual App metadata jobs through native thumb read and
guarded session adoption. Capture original proof before awaits; validate source/row,
actual owner/run/caps/self/deadline at each await and final adoption. No storage binding
or descriptor across network. Existing native Catalog remains opaque: App Host run
is not a promise to observe every native reconnect epoch. Native preflight rejects
revoked receipts; already serialized historical metadata never becomes new authority
by looking up a current replacement. No native retry or fallback lookup.

Treat PathResult as private untrusted input. Validate it whole, then open only through
genuine original account-cache anchored CacheRead/CacheFile and DirectoryLifetime.
Retain actual binding/directory/FD/session guards through real IO/close/drain, including
lost callers and shutdown waiters. Require regular/single-link/owner/mode/inode and
unchanged file invariants. Missing Path means unavailable; no arbitrary filesystem
authority, path rewriting or deletion/cleanup permission is granted.

Actual bytes<=2MiB; inspect the bounded full static container and dimensions/pixels.
Reject APNG/animated WebP, unknown formats and disagreement rather than relying only
on a first-header recognizer or filename. JPEG/PNG/WebP recognition is not codec or
authenticity proof; actual browser decode has its own gate. Static thumbnails of an
animated/video sticker are allowed but must be labelled static previews.

Extend cached-media's INTERNAL target with genuine StickerThumbnail ownership, or
an equivalently narrow reviewed purpose-specific target. Never fabricate MessageRow,
History selection/thread/rowKey or SQL media metadata. Preserve all original History
checks. Unambiguous shared session tokens and the existing TWO session capacity;
do not evict another viewer, mint a parallel unbounded registry or change limits.
Session close/revocation/idle timeout keeps real guards until actual settled work.
Proof expiry and job deadline apply through actual file work, installation and
descriptor adoption. They must not be checked only after a slow file was installed.
An already accepted session then uses the existing session idle/hard lifetime,
while original owner/run/caps/self/scope controls remain in force on every read.

Use the already proven trusted-main ch-media image route/nativeImageSource.
Existing cached_media_bytes/binaryMediaSource rejects images and remains unchanged.
No file://, asset ACL, remote URL, extra HTTP server or renderer path access.

## Native prerequisite, unchanged stickers.thumb signature/result

One nonwaiting actual thumbnail lane per account ID, at most FOUR actual thumbnail
jobs per plugin. Capture exact original Account/client/Catalog/caps/known self and
synchronously resolve the issued Document before the first await; do not wait on
Catalog's16 network lock. Existing bounded DownloadQueue may remain within actual
owned job limits. Fresh actual GetMe and original control checks surround native IO;
original Catalog revocation/readiness changes invalidate late publication/adoption.
Fixed registry deadline, shielded actual job, cancellation signal without releasing
slots or filesystem ownership until real settlement. Start/reconnect/auth/stop revoke;
stop disconnects and drains actual jobs even if a drain waiter disappears.
Keep static2MiB validation and c313 fsync/publication checks. An already published
private cache file may remain after a late refusal; never invent rollback or delete it.

## UI and gates

One explicit Load static preview on an issued visible row; one inline image section
inside StickerChoicesPanel with Close preview. No load on render/scroll/focus/Show
more/locale/source change. Purpose-specific predicate works with actionContext:null;
capture immutable account/source/list epoch/proof/row fingerprint. Shared actual
client-wide cached-media open/source lane, no waiting queue or main-viewer eviction.
Source/read refresh/account/run/reset/storage/caps/close and admitted favorite write
invalidate adoption. Late descriptor closes; late source detaches/disposes/closes
exactly once, without releasing admission before settlement or resurrecting an image.
Use existing StrictMode-safe image resource attachment/cleanup. Preserve main viewer,
thread/topic/text/reply/caption/files/outbox/jobs. RU/EN375 focus/pointer/long literal text.

Required cloud gates: atomic six-field migration/null independence; actual original
proof and path/FD/type/size/container cases; native held queue/download/fsync/caller
loss/deadline/self/run/caps/stop drain; App shared capacity/actual lost caller/session
cleanup/foreign root/inode changes; explicit UI/no automatic IO/stale late responses/
favorite admission/no resurrection. Extend actual native WebKit smoke to exercise a
genuine synthetic thumbnail target and decode/Close/old-token refusal, retaining the
existing History-image and audio/video gates. No real account or local runtime/build/
dependency/test work; all execution gates stay in Actions.
