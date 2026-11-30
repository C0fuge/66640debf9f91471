# ADR 0054: Original-owned ordinary video sticker playback

Accepted by primary2026-12-01 on verifiedApp77/native70 main ee80b67. One App
read(candidate78) plus existing native stickers.clip(candidate71), API1.3/schema15
unchanged. Bounded VIDEO-only UI slice. TGS rendering remains pending; no Lottie,
flate2 or other dependency is installed. No claim of general animated playback.

## Native full ordinary clip read

Existing stickers.clip/stickers.play takes{account_id,sticker_id}, returns PathResult
with actual private path,60s. Resolve original issued d before firstawait and retain
immutable Document/id/hash/file_reference/dc/mime/size, exact Account/client/Catalog
public epoch/caps/known self. Fresh full GetMe and original controls through actual
queue/download/thread fsync/publication/final Path. No rawID, reference refresh,
History stub, live URL, premium effect or automatic retry. Static input refuses
before IO. Main Document only: ordinary TGS(application/x-tgsticker) or video/webm.
Local bounds: positive TGS<=256KiB, WebM<=8MiB, declared/actual size exact. These
are local bounds, not statements of Telegram server limits. Native TGS retrieval
is not GUI animation support. Missing/null native path is unavailable.

Reuse proven DownloadQueue/cache.atomic_file and fd-safe original checks. One actual
clip/account,4/plugin; no waiting request queue or early capacity release. Retained
shielded actual tasks survive lost callers/cancellation/timeout until true settle;
stop/reconnect/auth invalidate and disconnect/drain. Favorite/manage public epoch
revocation defeats pending publication and old d, including actual fsync workers.
No cache path crosses the App/renderer boundary.

## Exactly one App read and independent original proof

openStickerClip({accountId,stickerId,clipContext}) -> existing exact4
CachedMediaDescriptor, kind:'video',mime:'video/webm',canonical byteLength/sessionId.
Recent/Favorites outer8->9 required-nullable clipContext; pack detail8->9 likewise.
Inner5, search5, pack-summary5 unchanged. Independent128/fixed5min/no live eviction
original owner/run/caps/self/scope/source/exactissued-five-field-row proofs. Issue
clip proof ONLY for actual Video rows in this slice; Animated/Static never grant
playback. Inherit source expiry; detail never renews it. Existing thumbnail,
favorite, read, send and management contexts never authorize full clip IO.

Use pinned shared4 actual metadata jobs/Life/Directory, no binding across native
await, full original controls/deadline/TTL through actual file validation/session
installation/descriptor adoption, including lost caller cleanup. New narrow
StickerClip CacheRead target; no fake History row/lease or filesystem authority.
Reuse real account-cache anchored FD/inode/Directory and final genuine binding,
session2 TOTAL with History/thumbnail and same viewer4 actual IO/no queue. Once
accepted, existing idle/hard session lifetime and Close/drain rules apply. Original
scope/lifecycle always remain required. Do not reopen by path after FD capture.

Whole bounded WebM validation before session: full EBML/container/track walk with
bounded element count/depth; exact VP9 video track/noaudio, sane dimensions<=512
with one512 side, finite observed duration<=3s, reject malformed/unknown codec or
contradictory container. Full declared/actual bytes<=8MiB. Use existing generic
native binary media command -> owned Blob resource with exact descriptor/origin/
owner/session/FD checks, no new renderer path/JSON body/fetch/HTTP/MIME widening.
No TGS/JSON is accepted as WebM or static image.

## Explicit UI, exact resource lifetime and cloud acceptance

One explicit Load video action for selected Video row, then native video controls
Play/Pause/seek, optional explicit loop. No mount/hover/grid/viewport autoplay,
URL input or premium effects. WS/native-source absence is honest unavailable.
Reuse owned resource provenance, dispose/detach decoder BEFORE native Close on
source/query/account change, cancellation, dialog close or stale late result.
All text/reply/file/caption/thread/topic/unresolved send identities stay unchanged.
RU/EN375 keyboard/focus/reachable controls and source/late-event guards remain.

Actual WebKit MUST exercise original fake native d/clip -> real App proof/FD/session
-> raw binary owned Blob -> VP9+alpha/noaudio synthetic fixture: real metadata,
play/seek/loop and drawImage/getImageData transparent corner + opaque moving pixel.
No fake events, VP8 substitution or ignored alpha. Preserve existing History
image/audio/video/static-thumbnail smoke gates. Decoder alpha failure blocks this
video playback claim: keep branch unpromoted and report actual limitation; no
unreviewed transcoder or HTTP fallback. Existing native smoke choice shape becomes9.

Meaningful cloud evidence: actual native TL/SDK retrieval and readonly gate;
malformed/container/size/duration/codec/audio/descriptor/purpose refusals; original
owner/run/self/caps/sourceTTL after actual held queue/fsync/read/adoption; lost
caller,2sessions/4IO/4metadata capacity, directory/shutdown/remove drain; genuine
pack/search/recent video -> explicit selected playback with no History; Chromium
noautoIO/late close/drafts/RU375. Reuse shared established lifecycle regressions;
add focused clip-specific cases rather than a new broad combinatorial audit.
No local app runtime/tests/build/dependency installation. Actions only.
