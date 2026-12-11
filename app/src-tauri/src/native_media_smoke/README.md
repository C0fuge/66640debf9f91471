# Isolated native WebKit cached-media smoke

This opt-in Linux binary uses the same `cached_media.rs` adapter as the ordinary
application and real `App::request` open/close operations. Its fixture-only IPC
commands report bounded progress and the smoke outcome; they are absent from the
normal executable. The fixture Core uses MemorySecretStore, synthetic cache bytes,
an offline History account and genuine History selections. Its saved photo also
exercises chat-list thumbnail selection, native decoding and token closure. ADR0048 additionally
starts a separate disposable synthetic sticker peer with base stickers only; no
real account/session or network client is started. WebKit profile and Tauri directories
are separately temporary. No user path, account, network download or legacy data
is used. Images use the production strict custom route. Audio/video use the
production `cached_media_bytes` raw binary IPC command, then actual local Blob
URLs under ADR0043; no replacement protocol handler supplies bytes.

Cloud-only entry point, after the normal frontend build:

```sh
bash app/src-tauri/tools/native-media-smoke.sh
```

The runner needs the normal GTK/WebKit dependencies plus `xvfb`, `ffmpeg`,
`pulseaudio`, `gstreamer1.0-plugins-good`, `gstreamer1.0-plugins-bad`,
`gstreamer1.0-plugins-ugly` and `gstreamer1.0-libav`. It generates a four-second PCM
WAV and ten-second VP8 WebM from lavfi sources, embeds their finite bytes at build
time via `CH_MEDIA_SMOKE_ASSET_DIR`, and starts a dedicated D-Bus/Xvfb session and
its own PulseAudio null sink. It never kills any pre-existing audio service.

Assertions require actual image dimensions, raw IPC ArrayBuffers with exact
descriptor length/MIME, audio/video Blob metadata, native controls, explicit
playing and seeked events, decoder release before Blob revocation, subsequent
Blob decode refusal, production Close and genuine old native session404. The
media elements have no autoplay. Full native buffers, Blob and decoder copies
are explicit bounded per-file allocations (64MiB), not streaming or a global RSS
cap. Blob-backed seeking exercises the delivered local bytes.
The current-WebView-URL denial check changes only the real URL fragment with
`history.replaceState`, then restores the exact original URL. The production
guard rejects that fragment while the main label and live token remain equal.
The same actual fragment check refuses binary IPC before it can return bytes.
It does not pretend to navigate to a different loaded document or pathname;
custom schemes cannot rewrite paths via the HTML History API. Path rejection is
covered separately by the adapter's unit tests. See the primary
[HTML URL rewrite algorithm](https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten).

The final check requires an actual image-route200, exactly three successful raw
binary materializations, two original feature-only fixed Range206 assertions,
and one each for sticker thumbnails, sticker clips, profile photos and chat-list
thumbnails. The assertions invoke `App.cached_media_response` through its real worker and compare all
64 returned prefix bytes, actual full length/MIME and Content-Range against the
embedded synthetic assets. They are absent from the normal executable and accept
no arbitrary path/range/URL. This does not claim GStreamer supports ch-media:
WebKitGTK2.52.6 rejects that playback scheme before pipeline creation. Only the
raw IPC→Blob path is used for real audio/video decode/play/seek. Counters carry
no path/token and grant no IO or lifetime rights.
The adapter's unit tests separately cover exact routes, methods/body, duplicate
Range, HEAD/error lengths and optional-Origin matching. App tests cover positional
range bytes and actual original-owner/FD/drain boundaries.

Both the script's external timeout and binary's completion watchdog fail the gate
on missing codec/event completion. No native runtime result has been claimed by
source review. Platform/codec failures must be investigated with the actual cloud
log, not converted into skips or production CSP/authority relaxations.

The harness reports fixed stages for the initial location, actual JSON Open,
descriptor, image decode/dimensions, current-URL/binary refusal, negative MIME and
length checks, fixed range assertion, raw binary length, Blob creation, metadata,
duration, controls, playing, seek, replay, decoder/Blob disposal, actual Close,
revoked-Blob refusal and genuine closed native-session404. A failed
stage is captured before best-effort cleanup can change it. Core errors are
limited to the fixed public error code; native `MediaError.code` is 0–4 and
exception names are allowlisted. Exception messages, command params, selections,
session tokens and literal URLs are never logged. Actual main-document locations
are classified by fixed scheme/host/path/port tags and query/fragment presence;
`path=empty` distinguishes Tauri's exact bundled root from `/` and `/index.html`.

Feature-only adapter observations include the actual request method, fixed
scheme/host/path classifications, optional-Origin classification, Range presence,
returned HTTP status, nonempty-body flag and total/full/Range counters. At most
64 request records and 96 progress records are emitted. One bounded last-request
snapshot remains available afterward, including denials before App IO; counters
continue to observe every real route response. Separate raw-binary and exact-byte
range-probe counters observe their actual successful commands. No
observation grants authority or substitutes for
actual image/media events. The watchdog and existing event deadlines still fail.

`cached_media_bytes` is registered in the normal Linux binary and this harness.
Its injected WebviewWindow is the actual caller from Tauri's CommandArg, not a
JSON window argument. Both current trusted-origin checks surround the same App
full GET; only canonical session/MIME/positive decimal-length expectations are
accepted and can only refuse actual bytes. A non200/partial/wrong-type/wrong-size
response gives one fixed sanitized error. No JSON/base64 body, new App JSON
method, file URI, local HTTP server, environment scheme bypass, new IO pool or
filesystem ACL is introduced. CSP adds only `blob:` to `media-src`.

Pinned Tauri 2.12.7 `src/manager/webview.rs` (the `WebviewUrl::App` branch) omits
`index.html` from the URL; `src/manager/mod.rs` returns `tauri://localhost` on Linux
and maps its empty asset path to `index.html`. Therefore the production exact-root
guard accepts that empty path as well as `/` and `/index.html`. The same tests
continue to reject a bare root carrying user info, a port, query or fragment.
Cloud execution is still required; source inspection does not prove codec support.

ADR0048 extends the same executable with an actual purpose-specific thumbnail
flow after all three original History gates. WebKit calls listStickerChoices,
checks the exact nine-field result with actionContext:null, sendContext:null,
required nullable choicePackContext, clipContext:null and previewContext present, and opens the issued row through openStickerThumbnail. The raw synthetic
peer returns only the actual original account-cache PathResult; the App opens it
through its real binding/CacheRead/FD and full<=2MiB static-container validation.
The image must actually decode with positive natural dimensions via ch-media;
the exact64-byte native range must match the embedded PNG. Binary image IPC must
still refuse. Real Close must then give native404 and old-image decode refusal.
No History row/selection, preview token or viewer descriptor is fabricated for
this target. Its native success counter is independently required to equal1;
all previous origin, History image, raw audio/video, Blob/play/seek/revoke and
closed-session checks/counters remain required. The proof's five-minute TTL and
job deadline cover installation; accepted sessions keep normal idle/hard limits.

ADR0054 adds an independent Video sticker peer and genuine clipContext/openStickerClip
flow after those gates. Both Chromium and native checks use
`sticker-video-fixture.sh` to encode the same two-second 512×512 lossless VP9 WebM
with real alpha, no audio and a moving opaque red box. The native gate requires
actual decoded canvas pixels at two seek positions: transparent background,
opaque red box, and the previous box position transparent after movement. It also
requires native controls, real Play/Pause/seek and loop wrap, decoder detachment,
Close and old-session refusal. Container AlphaMode metadata alone cannot pass.
The existing VP8 History fixture and its assertions remain independent. Missing
VP9/alpha support fails this gate; no skip or alternate codec grants promotion.
