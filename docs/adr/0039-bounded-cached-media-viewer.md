# ADR 0039: Bounded original-owned cached media viewer

Status: Accepted by primary review, 2026-11-30.

Transport amendment: ADR0043 supersedes the audio/video custom-scheme transport
and adapter hook below after actual WebKitGTK incompatibility was established.
Images retain the guarded scheme; audio/video use bounded raw native IPC and
adapter-owned Blob resources. Original ownership/IO/session/JSON contracts remain.

Exact bounded implementation contract; runtime verification remains required.
Read actual CH sources and locally installed Tauri 2.12.7 source; no runtime,
network client, dependencies, tests, builds, settings or account data accessed.

## Proposed user result

From an actual cached History message, open an image viewer or audio/video player
with native WebView controls, Close/Escape and an honest unsupported-format/error
notice. No automatic download, read receipt, file publication or media-ready
write. Keep the existing explicit Download and Save-copy actions separate.
Opening a remote shared-media preview first uses its existing genuine cached
navigation context; a preview itself cannot authorize file access. Uncached items
say to download explicitly, then explicitly open the newly observed cached item.

This is a useful bounded viewer, not transcoding, albums, arbitrary document/HTML
rendering, external playback or streaming directly from a messenger. Propose an
initial 64 MiB **actual file** limit for every format, plus the existing 2 GiB
CacheFile ceiling; larger cached files remain saveable by the existing feature.
This product limit needs primary acceptance. Native codec availability is real:
unsupported codecs get a clear notice, never a promise inferred from MIME alone.

## Existing authority and IO: reuse, with narrow additions

- `crates/ch-app/src/cache_file.rs`: actual held `CacheFile`, anchored directory
  descriptors from `/`, strict relative containment under the configured cache
  root, no symlinks, regular same-UID/nlink=1 file, device/inode/size/mtime/ctime
  fingerprint, ancestor/path checks, 64 KiB copy checkpoints and 2 GiB ceiling.
  This proves local descriptor/path stability, **not messenger authenticity**.
  It currently has `copy_to`, metadata and check_unchanged, not range reading.
- `media.rs:243+::CacheRead`: CacheFile + actual `StageReadScope` +
  `DirectoryLifetime`, with the real directory lock checked against Core.
  It is App-private, not an existing generic Core cached-media API. Extract only
  this held-reader wrapper to a small App module if needed by both save and
  viewer; preserve existing save/drop behavior. Do not reuse MediaJobs' old
  row/plugin-only Target check as original-generation authority.
- `runtime/accounts/storage.rs:209+`: genuine non-Clone
  `AccountStorageBinding` retains the account-removal read lease. Capture an
  `AccountStorageObservation` from the existing History ownerContext, then use
  `storage_binding_for_observation` only. It refuses equal-ID/equal-birth Gate
  replacements and configured directory aliases; matching labels are insufficient.
- `StageMutations::check_binding` checks the actual Core/catalog issuer;
  `read_scope` is negative descriptor accounting through actual drop. Neither
  this scope nor DirectoryLifetime nor a DB closure grants historical-reader
  closure, source retirement, cleanup, quota credit or cached-byte authenticity.
  ManagedStage::AccountRoot is explicitly directory-only removal anchoring;
  upload-stage proof/read APIs must not be repurposed as cached-message authority.

Minimal reader addition: `CacheFile::read_range(&self, offset:u64, length:u32,
check: impl FnMut()->bool) -> Result<Vec<u8>>`, Unix `FileExt::read_at`, checked
arithmetic, exact length/no premature EOF, validate descriptor and pathname before
and after, and check descriptor/control between 64 KiB chunks. No shared seek
cursor, pathname reopen or writer. Non-Unix stays honestly unsupported until an
actual equally scoped implementation is proved.

## Exact proposed App and native surface

**Two JSON App operations**, no plugin/schema amendment (App52 -> App54 if that
parent gate is promoted first):

1. `openCachedMedia({thread, selection}) -> {sessionId, kind, mime, byteLength}`.
   `selection` is existing strict `{messageId,rowKey,ownerContext}`; kind is
   `image|audio|video`, mime a narrow approved literal, byteLength canonical u64
   decimal. sessionId is fresh random 128-bit opaque token, not an encoded path.
   Bridge resolves the actual History ownerContext before asynchronous work;
   this context proves original owner, not arbitrary page membership. The actual
   DB snapshot must still verify exact rowKey/message/thread and eligibility.
2. `closeCachedMedia({sessionId}) -> null`, strict token shape, idempotent for an
   unknown/already expired/closed token (this grants no read authority). Never
   exposes an OS path/handle. Close is revocation, not a claim an in-flight syscall completed.

Opening is strictly read-only; missing cache -> not_found/notCached, owner/row/
file change -> conflict, storage failure -> sanitized storageUnavailable,
unsupported type/platform/size -> unsupported, actual capacity -> conflict.
Lost open reply cannot cause a write or create retry safety claims: the bounded
orphan session expires. No automatic reopen/retry after an ambiguous transport
failure. Explicit retry is a fresh read and still subject to real capacity.

Actual binary bytes use **one private native custom scheme**, not JSON/base64,
asset protocol, local HTTP listener, `file://`, arbitrary URL or OS open action:
`ch-media://localhost/<sessionId>` on the currently targeted Linux desktop.
The native adapter constructs this exact URL from a validated descriptor; App
JSON does not return a plugin-supplied URL. No path, account ID, filename, query,
fragment, percent-encoded components or redirects are accepted in the route.

Tauri 2.12.7 already provides
`Builder::register_asynchronous_uri_scheme_protocol` (app.rs:2335),
`UriSchemeContext::webview_label` (2641+) and an asynchronous responder owning a
complete Vec/Cow body. Register a tiny main-window-only handler in main.rs;
resolve the managed Arc<App> from ctx, check `webview_label == "main"`, exact
scheme/authority/token/method and empty request body, and move work into the
owned finite reader service. Do not execute blocking filesystem IO on the UI
thread. Error responses are small static bodies with no paths/tokens/OS errors.
An Origin header, when present, must match the trusted local main WebView origin;
never reflect arbitrary Origin or use credentialed/wildcard CORS. Test actual
WebKit src/range behavior in the final native gate. Tauri's own protocol/mod.rs
states Windows/Android use `http(s)://<scheme>.localhost`, Linux/macOS custom
scheme URLs; do not silently claim those unverified platforms work.

GET/HEAD only. HEAD returns actual bounded size/type, no file bytes. GET supports
one syntactically bounded bytes range: closed, open-ended or suffix; reject
multiple/overflow/malformed/unsatisfiable ranges with tested static 416 behavior.
Satisfiable ranges may be capped to **1 MiB** and return truthful 206 and exact
Content-Range/Length; no invented EOF. A GET without Range must return genuine
200/all bytes (up to the explicit 64 MiB file limit), not an unsolicited 206 or a
truncated 200. This matters because an initial image/media fetch may lack Range.
Always `Accept-Ranges: bytes`, `Cache-Control: no-store`, nosniff, explicit safe
Content-Type, no filename-derived headers. Full 200 is bounded buffering, **not**
a claim that Tauri exposes a streaming body; the current responder accepts a
complete Vec. Four simultaneous full reads can use up to 256 MiB of App response
buffers; decode/WebView caching is separate and must not be described as a global
memory cap. Primary may lower the size/read limits before accepting this slice.

CSP current `img-src 'self' data: blob:` / implicit default media-src blocks this
new scheme. Add only `ch-media:` to img-src and an explicit `media-src ch-media:`;
do not widen default/connect/frame/object sources or enable fs/asset/shell ACL.
Keep allowlisted data formats only: raster JPEG/PNG/WebP (no HTML/SVG) and actual
recognized MP4/WebM/Ogg/MP3/WAV containers. MIME declaration/file extension alone
is not authority: bounded actual header recognition must agree with the selected
category, reject ambiguous/unknown content, and cap available raster dimensions
(e.g. 32M pixels). Browser decode failure remains honest unsupported playback.
No parser may scan the entire file without the same size/byte/job budgets.

## Original lifetime and completion

Open captures owner before metadata, then uses a genuine original binding for
one actual DB snapshot of owner/parent/topic/message incarnation, scope, eligible
non-local/non-scheduled/non-deleted cached attachment, full Media fingerprint
excluding only local path/thumb path, and **exact private cached path separately**.
Retain message birth/row/sent/direction/sender and parent/topic birth identities;
no later by-ID recapture. Open CacheRead only from HostConfig cache_dir(account)
and that exact validated DB path, check StageMutations::check_binding, then
recheck original DB target and actual FD before issuing the token. No Host call
or running/caps requirement: configured original cached content works offline,
including disabled accounts, as existing cached History does. This is a proposed
explicit viewer behavior, not a change to Download/Save authority.

Keep at most **two live sessions**, with actual CacheRead + original binding in
an Arc-owned session; fields/drop order close file/anchored directories first,
then StageReadScope, account binding and real directory lock. A session stores
only bounded target identity, path/fingerprint, safe format and actual length;
never a whole Message/Profile, secret or replay authority. Its FD can intentionally
block account directory removal only until actual revocation closes it.

Use a small viewer-specific **four actual owned jobs**, nonwaiting admission,
no unbounded syscall queue. Session removal/close/idle expiry/owner revocation/
storage failure immediately prevents new work and drops registry ownership; an
actual range worker retains the same session, binding, StageReadScope and
DirectoryLifetime until its synchronous read settles, even if a responder or
caller disappears. No abort/timeout is treated as syscall or FD settlement.
Idle expiry 60s refreshed by genuine byte requests, hard lifetime 30min; two
bounded revocation/expiry waiters remove orphan opens and idle held FDs even if
the UI loses its open reply. Token is process-local and never persisted/logged.

Every range/HEAD uses that exact original session, validates current bound DB
snapshot + exact private path/media fingerprint and FD before IO, checks control
between chunks, then final original snapshot/FD/control before releasing bytes.
Do not hold a DB transaction/mutex over filesystem reads. No media descriptor or
MediaReady/cache update is fabricated to make a changed file appear current.
Account removal cancels the owner token first and waits for actual binding/reader
drop; old sessions never rearm after a canceled/failed remove. A new explicit open
may capture a new genuine History observation if available. Stop/restart alone
need not revoke offline bytes because ownership is local, not native-run authority.

A response authorized before a concurrent close may already be in WebView memory;
it cannot be unsent. UI generation guards must discard late completion and clear
src on close/invalidation. Do not promise erasure of previously delivered bytes.
Read failures do not become physical-write outcomeUnknown. Native Close/exit
revokes then joins actual reader jobs **before Core teardown**, through App's
existing owned shutdown task even when the shutdown caller is lost. Observe
original owner revocation directly, not solely coarse account invalidations;
preferences/unrelated messages must not gratuitously stop playback. Relevant
target updates are checked before each response; UI targeted delete/media changes
clear the viewer, without changing Composer/thread selection/drafts.

## Integration and meaningful final gate

Affected modules: narrow CacheRead extraction + cache_file range method/tests;
new App viewer service, two wire/bridge operations, library shutdown/drain;
Tauri tiny scheme adapter + CSP; typed CoreClient native adapter; one modal/player
controller, literal RU/EN copy and browser fixture transport. Current browser
harness is authenticated bounded WebSocket JSON (256 KiB frames), not a media HTTP
server: do not add huge base64 responses or pretend that a fixture blob proves
production scoped IO. Use explicitly synthetic fixture media URLs for browser UX
and real App reader tests; add the tiny native-scheme adapter harness/native
WebKit smoke to verify actual scheme/CSP/Range independently. No new permanent
listener merely for this feature. No effects on legacy data, real accounts,
backup/source reclamation, upload send jobs, preferences or bubble alignment.

Required tests before calling the slice ready:
- Actual synthetic cached JPEG/audio/video -> open/range/close, literal names,
  no Host calls/receipts/DB/cache writes; uncached stays uncached. Offline/disabled
  original owner succeeds. Forged/expired/foreign History owner and rowKey fail.
- Path outside cache, symlink ancestors/final, hardlink/FIFO/device, root alias,
  same-path replacement, append/truncate/in-place mutation, wrong Core issuer,
  equal-ID/equal-birth owner/message/parent recreation and changed media/path.
- Exact bytes for boundary/open/suffix ranges, arithmetic/multi-range/header/body
  abuse, empty/oversize/unsupported/SVG-as-image and declared MIME mismatch;
  HEAD/full200/206/416 correct lengths, no silent truncated success or path leaks.
- Hold **actual blocking range**: fifth actual job and third live session refuse;
  caller/responder loss and canceled shutdown waiter retain real read permits,
  binding and directory until release. Account removal revokes first and waits;
  no remove+shutdown success race assertion. Release-on-unwind fixture guards.
- Real StageReadScope exclusion is vetoed while the actual descriptor survives,
  and succeeds only after it closes; no metadata callback is substituted as a
  historical-reader closure proof. Storage failure closes sessions, no reopen.
- Native protocol label/origin/route/method/CSP, no external/file/asset navigation;
  actual seeking/playback and unsupported codec notice. UI close/reopen late
  read, stop/owner removal, keyboard/Escape/focus, 375x667, RU/EN and preserving
  text/reply/caption/Ready/unknown-file/outbox state. No autoplay audio/video.

Recommend accept one ADR with these two App ops, transport/size/lifetime limits,
then split actual reader/App/native adapter and UI/browser work. No code before
primary reviews the limit, offline behavior and custom-scheme boundary.

## Primary decisions and paired seams

Accept the proposed offline/disabled-account behavior, two JSON operations
(App52→54), 64MiB actual-file limit, two sessions/four actual jobs, 1MiB range
body, 32M raster-pixel cap, 60s idle/30min hard expiry and Linux trusted-main
transport. Larger media/codecs/albums remain explicit follow-up work. Full GET
buffers and WebView decode do not constitute a global memory cap. No autoplay,
automatic download, recovery or reopen. No generic Core closure framework.

The native-adapter internal Rust seam, not JSON/plugin RPC, is:

```rust
pub struct CachedMediaRequest {
    pub session_id: String,
    pub range: Option<String>,
    pub head: bool,
}
pub struct CachedMediaResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub content_length: u64,
    pub content_range: Option<String>,
    pub body: Vec<u8>,
}
// Actual jobs survive a lost waiter/responder.
pub async fn cached_media_response(&self, request: CachedMediaRequest) -> CachedMediaResponse;
```

Responses and headers use finite safe literals, never OS errors/filenames/paths.
HEAD ignores Range, validates the original session, reports full size and sends
no bytes. Error HEAD bodies are empty too, with the corresponding static error
Content-Length. Range parsing/arithmetic/size lives in App. The native adapter
checks one bounded Range header, trusted route/origin/label, GET/HEAD and empty
body; it adds no queue, reader pool or file reopen. Actual App jobs drain before
Core teardown.

CoreClient may add one OPTIONAL adapter-local cachedMediaUrl(sessionId) hook,
not a third JSON operation. Native validates exact lower-hex128-bit shape and
builds only ch-media://localhost/<token>. Ordinary browser/WebSocket transport
leaves it absent and viewer controls unavailable. Synthetic browser fixtures
may map only their issued tokens to fixture Blob URLs; never accept URLs from
JSON/plugin data, arbitrary paths, query or fragment.

A main label alone cannot authorize a navigated external page: validate the
current trusted bundled main URL/origin too, with only the known local dev origin
in development builds. Do not treat a URL library's opaque null origin as a
wildcard. Optional Origin must match exactly; no wildcard/credential reflection.
Preserve all other CSP/ACL restrictions.

Require real isolated native WebKit smoke alongside App FD/range tests and
fixture Chromium UX. A feature/test-only headless native synthetic harness may
use its own temp Core/MemorySecretStore and embedded synthetic assets, the same
production scheme adapter and trusted main origin. Never use real default data
or expose test handlers in the normal executable. Extra cloud test packages may
be explicit and task-specific; no local runtime/toolchain/dependency work.
