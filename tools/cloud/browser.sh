#!/usr/bin/env bash
set -euo pipefail
# No provider credentials or real accounts: only synthetic UI fixtures.
chrome_bin="$(command -v google-chrome || command -v google-chrome-stable || true)"
if [ -z "$chrome_bin" ]; then echo "System Chrome missing from runner image" >&2; exit 1; fi
browser_prefix="$RUNNER_TEMP/ui-browser-tools"
npm install --prefix "$browser_prefix" --ignore-scripts --no-audit --no-fund --package-lock=false 'playwright-core@1.65.1'
export NODE_PATH="$browser_prefix/node_modules"
export CH_CHROMIUM="$chrome_bin"
export CH_SCREENSHOT_DIR="$RUNNER_TEMP/ci-result/browser"
mkdir -p "$CH_SCREENSHOT_DIR"
# Generate the shared genuine VP9+alpha fixture in CI, never on the user's host.
if ! command -v ffmpeg >/dev/null || ! command -v ffprobe >/dev/null; then
  # Match the native job's signed official HTTPS sources without changing the
  # runner's apt configuration. Leave time in the quick job for browser checks.
  ubuntu_source_dir=$(mktemp -d "$RUNNER_TEMP/ubuntu-sources.XXXXXX")
  ubuntu_sources="$ubuntu_source_dir/ubuntu.sources"
  python3 tools/cloud/ubuntu_sources.py /etc/apt/sources.list.d/ubuntu.sources "$ubuntu_sources"
  apt_options=(-o Acquire::Retries=2 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30
    -o "Dir::Etc::sourcelist=$ubuntu_sources" -o Dir::Etc::sourceparts=-)
  # A signed release can reach the mirror before its matching index. Retry
  # the whole update so apt obtains a consistent release and package list.
  for attempt in 1 2; do
    if sudo timeout --signal=TERM --kill-after=15s 3m apt-get "${apt_options[@]}" \
      -o APT::Update::Error-Mode=any update; then
      break
    fi
    if [ "$attempt" -eq 2 ]; then exit 1; fi
    sleep 20
  done
  sudo timeout --signal=TERM --kill-after=15s 5m apt-get "${apt_options[@]}" \
    install -y --no-install-recommends ffmpeg
fi
bash app/src-tauri/tools/sticker-video-fixture.sh app/ui/public/sticker-smoke-vp9-alpha.webm
cd app/ui
node tests/browser/accounts.mjs
node tests/browser/actions.mjs
node tests/browser/media.mjs
node tests/browser/polls.mjs
node tests/browser/media-jobs.mjs
node tests/browser/reactions.mjs
node tests/browser/reactionMotion.mjs
node tests/browser/files.mjs
node tests/browser/voice-recording.mjs
node tests/browser/video-note-recording.mjs
node tests/browser/scheduled-text.mjs
node tests/browser/unread-attention.mjs
node tests/browser/open-read.mjs
node tests/browser/channel-comments.mjs
node tests/browser/service-rows.mjs
node tests/browser/chat-thumbnails.mjs
node tests/browser/localFolders.mjs
node tests/browser/chatFlags.mjs
node tests/browser/storage-settings.mjs
