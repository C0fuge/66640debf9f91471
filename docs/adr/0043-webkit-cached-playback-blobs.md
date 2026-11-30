# ADR 0043: bounded native Blob playback on WebKitGTK

Accepted by primary review, 2026-11-30. This amends ADR0039's audio/video
transport after actual WebKitGTK failure; it does not declare runtime success.
The two App JSON operations, original ownership, format limits, held readers,
real job admission and session lifetime remain unchanged.

## Actual incompatibility

Run46349047681 proves native image decoding, untrusted-document403, closed-token404
and an actual audio Range206, followed by MediaError4 before loadedmetadata.
The installed WebKitGTK2.52.6 tagged source accepts blob/data/file/http/https for
GStreamer and its WebKit source only handles HTTP/HTTPS/blob. Merely changing an
environment allowlist does not implement a custom-scheme playback source.
Exact primary evidence: CH-notes/native-media-audio-protocol-20261130.md.

## Accepted transport

Images retain the strict existing ch-media route and original main-window checks.
Audio/video use ONE native-only asynchronous binary IPC command,
`cached_media_bytes`, registered in normal Linux Tauri and the isolated harness.
It accepts only the canonical32-hex session ID and expected safe MIME/length from
the descriptor as negative equality checks. No path, URL, account selector, new
Core JSON operation, plugin method or filesystem permission is added.

The command checks its actual main calling webview/current trusted bundled or
known development URL before and after awaiting the SAME
`App.cached_media_response` full GET. That existing service owns all actual IO,
four admitted jobs, original owner/binding/FD/fingerprint/control and shutdown
drain. Require200, actual known audio/video MIME, exact positive body/descriptor
length <=64MiB. Return a real Tauri raw binary response (ArrayBuffer/typed bytes),
never JSON/base64, arbitrary error text or a new body-copy worker pool.

The native frontend adapter materializes a Blob from those actual bytes and the
validated descriptor. Images get a fixed native source. Both return an adapter-
owned, nonserializable resource `{url,dispose()}` from the optional async hook
`cachedMediaSource(descriptor)`. Shared helper factories track real ownership and
session identity in an internal WeakMap; JSON/plugin data cannot manufacture a
resource, external URL, callback or Blob provenance. WS has no hook; synthetic
browser fixtures explicitly create their own owned Blob resources.

Keep the client-wide actual pending open lane through descriptor opening AND
binary materialization. Close/disposal/source or owner change invalidates adoption
without inventing settlement. A late resource is disposed and its genuine native
session explicitly closed. Validate the original epoch again after the awaited
hook. Every adopted resource is disposed exactly once, including decoder failure,
hard reset, account replacement/remount and cleanup. Pause/remove src/load the
media element before revoking its Blob URL; also request native Close as before.
No native FD/permit closure may be inferred from URL revocation or UI cleanup.

Each full file is capped at64MiB, at most two native sessions and four actual IO
jobs; the UI permits one pending open/materialization. Full binary buffers and
Blob/decoder copies are explicit bounded per-file allocations, not a streaming
or global RSS-cap claim. Blob-backed seeking uses the actual delivered local
bytes. No HTTP server, ports, file URI, asset protocol, environment bypass,
external player, network fetch or media download is introduced.

CSP adds blob: ONLY to media-src alongside the existing ch-media entry. No
connect/default/script/frame/filesystem/IPC ACL expansion. No autoplay.

## Meaningful gate

Require real WebKit image/custom-route checks, raw native binary audio/video
materialization, actual Blob metadata/playing/seeked/native controls, explicit
resource disposal/Close and stale native token refusal. Keep original format,
source/owner/FD/expiry/range/HEAD/unit and real App lifetime tests. Range206 is
tested by an isolated feature-only IPC probe against the genuine App range worker
and actual cached bytes; it is not claimed as the GStreamer custom-scheme path.
Replace the obsolete GStreamer ch-media range expectation with explicit native
binary/full and actual Blob-play/seek evidence, never a skip or fake event.

Test malformed binary/length/MIME/resource provenance, actual pending open lane
through lost materialization, late resource disposal, repeated Close, hard owner
change, native read failure and unchanged draft/job state. Full source review,
all standard checks, actual WebKit and EN/RU375 browser/visual checks must pass
on the exact candidate before promotion. A source plan or Blob fixture is not
proof of native playback.
