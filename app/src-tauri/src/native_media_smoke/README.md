# Isolated native WebKit cached-media smoke

This opt-in Linux binary uses the same `cached_media.rs` adapter as the ordinary
application and real `App::request` open/close operations. Its fixture-only IPC
commands report bounded progress and the smoke outcome; they are absent from the
normal executable. The fixture Core uses MemorySecretStore, no account start, synthetic
cache bytes and genuine History selections. WebKit profile and Tauri directories
are separately temporary. No user path, account, network download or legacy data
is used. No Blob URL or replacement media protocol handler provides the bytes.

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

Assertions require actual image dimensions, audio/video metadata, native controls,
playing and seeked events, explicit production Close and subsequent URL failure.
The current-WebView-URL denial check changes only the real URL fragment with
`history.replaceState`, then restores the exact original URL. The production
guard rejects that fragment while the main label and live token remain equal.
It does not pretend to navigate to a different loaded document or pathname;
custom schemes cannot rewrite paths via the HTML History API. Path rejection is
covered separately by the adapter's unit tests. See the primary
[HTML URL rewrite algorithm](https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten).

Only actual adapter 200/full-body and Range/206 reply counters can satisfy the
final check. The counters carry no path/token and grant no IO or lifetime rights.
The adapter's unit tests separately cover exact routes, methods/body, duplicate
Range, HEAD/error lengths and optional-Origin matching. App tests cover positional
range bytes and actual original-owner/FD/drain boundaries.

Both the script's external timeout and binary's completion watchdog fail the gate
on missing codec/event completion. No native runtime result has been claimed by
source review. Platform/codec failures must be investigated with the actual cloud
log, not converted into skips or production CSP/authority relaxations.

The harness reports fixed stages for the initial location, actual JSON Open,
descriptor, image decode/dimensions, current-URL refusal, metadata, duration,
controls, playing, seek, replay, actual Close and revoked-URL refusal. A failed
stage is captured before best-effort cleanup can change it. Core errors are
limited to the fixed public error code; native `MediaError.code` is 0–4 and
exception names are allowlisted. Exception messages, command params, selections,
session tokens and literal URLs are never logged. Actual main-document locations
are classified by fixed scheme/host/path/port tags and query/fragment presence;
`path=empty` distinguishes Tauri's exact bundled root from `/` and `/index.html`.

Feature-only adapter observations include the actual request method, fixed
scheme/host/path classifications, optional-Origin classification, Range presence,
returned HTTP status, nonempty-body flag and total/full/Range counters. At most
64 request records and 64 progress records are emitted. One bounded last-request
snapshot remains available afterward, including denials before App IO; counters
continue to observe every real response. The final native-counter assertion still
requires both a real nonempty 200 and a real requested Range/206 response. No
observation grants authority, changes the production CSP or substitutes for
actual image/media events. The watchdog and existing event deadlines still fail.

Pinned Tauri 2.12.7 `src/manager/webview.rs` (the `WebviewUrl::App` branch) omits
`index.html` from the URL; `src/manager/mod.rs` returns `tauri://localhost` on Linux
and maps its empty asset path to `index.html`. Therefore the production exact-root
guard accepts that empty path as well as `/` and `/index.html`. The same tests
continue to reject a bare root carrying user info, a port, query or fragment.
Cloud execution is still required; source inspection does not prove codec support.
