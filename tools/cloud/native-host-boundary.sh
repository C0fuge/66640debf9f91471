#!/usr/bin/env bash
# Actions-only dependency boundary. Normal workspace tests intentionally ignore it.
set -euo pipefail
repo_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)
cd "$repo_root"

# Reuse the Rust job's uv/Python setup and cache; do not repeat Telegram pytest.
(cd plugins/telegram && timeout --signal=TERM --kill-after=30s 5m uv sync --locked --dev)
export CH_TEST_TELEGRAM_PYTHON="$repo_root/plugins/telegram/.venv/bin/python"
export CH_TEST_TELEGRAM_BRIDGE="$repo_root/plugins/telegram/tests/ordinary_send_native.py"
test -x "$CH_TEST_TELEGRAM_PYTHON"
test -f "$CH_TEST_TELEGRAM_BRIDGE"

boundary_log=$(mktemp "$RUNNER_TEMP/ch-native-host-boundary.XXXXXX")
trap 'rm -f -- "$boundary_log"' EXIT
timeout --signal=TERM --kill-after=30s 5m cargo test --locked -p ch-core native_sdk_unmarked_send_errors_feed_real_host_reader_and_block_core_until_owned_drain -- --ignored 2>&1 | tee "$boundary_log"

# Cargo can succeed with zero matching tests. Require the named test and its
# one-test success summary before emitting the evidence consumed by the reporter.
python3 - "$boundary_log" <<'PY'
from pathlib import Path
import re
import sys

name = "native_sdk_unmarked_send_errors_feed_real_host_reader_and_block_core_until_owned_drain"
lines = Path(sys.argv[1]).read_text().splitlines()
tests = [line for line in lines if re.fullmatch(r"test \S+ \.\.\. \S+", line)]
if (len(tests) != 1
        or not re.fullmatch(r"test (?:\w+::)*" + name + r" \.\.\. ok", tests[0])
        or sum(bool(re.match(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", line))
               for line in lines) != 1):
    raise SystemExit("Native Host boundary evidence invalid: expected exactly one named passing test")
print(f"CH_NATIVE_HOST_BOUNDARY_V1: PASS test={name} passed=1 failed=0 ignored=0")
PY
