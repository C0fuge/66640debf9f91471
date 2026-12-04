#!/usr/bin/env bash
# Cloud-only opt-in test: synthetic codecs, disposable Core and native WebKit.
set -euo pipefail
if [[ "${1:-}" == --run ]]; then
  export PULSE_SERVER="unix:$XDG_RUNTIME_DIR/media-pulse"
  pulseaudio --daemonize=no --use-pid-file=no --exit-idle-time=-1 -n \
    --load="module-native-protocol-unix socket=$XDG_RUNTIME_DIR/media-pulse" \
    --load="module-null-sink sink_name=media_smoke" >"$XDG_RUNTIME_DIR/pulse.log" 2>&1 &
  audio_pid=$!
  trap 'kill "$audio_pid" 2>/dev/null || true; wait "$audio_pid" 2>/dev/null || true' EXIT
  for attempt in {1..100}; do
    if [[ -S "$XDG_RUNTIME_DIR/media-pulse" ]]; then break; fi
    kill -0 "$audio_pid"
    sleep 0.05
  done
  [[ -S "$XDG_RUNTIME_DIR/media-pulse" ]]
  xvfb-run -a -s '-screen 0 1280x900x24' timeout --foreground 110s "$2"
  exit
fi
repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
cd -- "$repo_root"
smoke_root=$(mktemp -d -t ch-native-media-smoke-XXXXXXXX)
trap 'rm -rf -- "$smoke_root"' EXIT
mkdir -p "$smoke_root/assets" "$smoke_root/config" "$smoke_root/cache" "$smoke_root/data" "$smoke_root/runtime"
chmod 700 "$smoke_root/runtime"
export CH_MEDIA_SMOKE_ASSET_DIR="$smoke_root/assets"
export XDG_CONFIG_HOME="$smoke_root/config" XDG_CACHE_HOME="$smoke_root/cache" XDG_DATA_HOME="$smoke_root/data" XDG_RUNTIME_DIR="$smoke_root/runtime"
ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'sine=frequency=440:sample_rate=16000:duration=4' \
  -c:a pcm_s16le "$CH_MEDIA_SMOKE_ASSET_DIR/tone.wav"
ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'testsrc2=size=640x360:rate=15:duration=10' \
  -c:v libvpx -deadline realtime -cpu-used 8 -threads 2 -b:v 2M -g 15 -pix_fmt yuv420p -an "$CH_MEDIA_SMOKE_ASSET_DIR/motion.webm"
bash "$repo_root/app/src-tauri/tools/sticker-video-fixture.sh" "$CH_MEDIA_SMOKE_ASSET_DIR/sticker-vp9-alpha.webm"
cargo clippy --locked -p contact-hub --bin cached-media-native-smoke --features native-media-smoke -- -D warnings
cargo build --locked -p contact-hub --bin cached-media-native-smoke --features native-media-smoke
binary="${CARGO_TARGET_DIR:-target}/debug/cached-media-native-smoke"
if [[ "$binary" != /* ]]; then binary="$repo_root/$binary"; fi
dbus-run-session -- bash "$repo_root/app/src-tauri/tools/native-media-smoke.sh" --run "$binary" \
  2>&1 | tee "$smoke_root/native-media.log"
photo_marker='native-profile-photo-smoke: PASS genuine ProfilePhoto purpose descriptor/route/Close/old-token refusal'
if [[ $(grep -Fxc -- "$photo_marker" "$smoke_root/native-media.log" || true) != 1 ]]; then
  echo 'Missing or ambiguous genuine profile-photo native smoke evidence' >&2
  exit 1
fi
