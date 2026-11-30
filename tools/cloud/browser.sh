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
  sudo apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=30 update
  sudo apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=30 install -y --no-install-recommends ffmpeg
fi
bash app/src-tauri/tools/sticker-video-fixture.sh app/ui/public/sticker-smoke-vp9-alpha.webm
cd app/ui
node tests/browser/accounts.mjs
node tests/browser/actions.mjs
node tests/browser/media.mjs
node tests/browser/polls.mjs
node tests/browser/media-jobs.mjs
node tests/browser/reactions.mjs
node tests/browser/files.mjs
node tests/browser/chatFlags.mjs
