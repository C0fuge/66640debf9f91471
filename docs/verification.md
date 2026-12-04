# Verification

## Compact cloud report: default for agents

All heavy application tests/builds remain in GitHub Actions. Collect their result
with one read-only command; this does not launch, retry, cancel or modify CI:

```bash
python3 tools/verification/cloud_report.py --repo OWNER/REPOSITORY --run RUN_ID --out /tmp/ch-ci-report
# Only when waiting is authorized: wait inside the script, without model polling.
python3 tools/verification/cloud_report.py --repo OWNER/REPOSITORY --run RUN_ID --out /tmp/ch-ci-report --wait
```

Requires Python 3.12+ and an authenticated `gh` CLI with read access. Stdout contains
a few status/count lines and bounded failure context. `report.json` and `report.md`
retain details. Full logs are processed by the script, not printed to the agent.
The collector checks required job conclusions, exact SHA-named artifacts, nonempty
logs, success summaries and both regular mode755 ELF64 x86-64 archive entries.
It never executes artifacts or extracts their files into the checkout. Missing,
expired, ambiguous or invalid evidence cannot become a passing result.
Exit codes: **0 passed, 1 failed, 2 incomplete/read error, 75 pending/wait timeout**.
Counts include independent invocations; skipped tests are not exercised support.

`CI report` in the cloud mirror runs after `Verify`, uploads the small report and
adds it to the Actions summary. It runs only report self-checks on reporting-code
changes; it does not run application builds. Read this report first. Open only the
specific failed log excerpt when necessary. Do not re-read every passing suite or
recheck unchanged screenshots. Existing browser behavior/geometry/focus tests remain
required; manual visual inspection targets new/changed UI and concrete failures.
Reports do not replace source review or authorize automatic promotion.

The Actions Rust entrypoint `tools/cloud/ci.sh rust` also requires the actual
Native SDK → MTProtoSender → Host boundary via `tools/cloud/native-host-boundary.sh`.
It syncs Telegram's locked dev dependencies in that job, sets absolute checkout
paths for `CH_TEST_TELEGRAM_PYTHON` and `CH_TEST_TELEGRAM_BRIDGE`, then explicitly
runs the ignored `native_sdk_unmarked_send_errors_feed_real_host_reader_and_block_core_until_owned_drain`
test. Dependency sync and the test each have a five-minute limit. Telegram pytest
remains in the quick job. A successful Cargo exit with zero selected tests is a
failure here: the helper requires exactly one named passing test and its success
summary before emitting `CH_NATIVE_HOST_BOUNDARY_V1: PASS ...`. The compact report
requires that marker exactly once in `rust.log`; absent, skipped or duplicate
evidence is incomplete. Older artifacts without this boundary marker cannot
establish this required coverage. Normal workspace runs still ignore this test.

The native WebKit smoke also requires exactly one
`native-profile-photo-smoke: PASS genuine ProfilePhoto purpose descriptor/route/Close/old-token refusal`
line in `native-media.log`. The real smoke emits it only after the actual
ProfilePhoto descriptor, image decode, guarded byte range, explicit Close and
old-token refusal pass alongside the existing media checks. Both the smoke
entrypoint and compact collector reject missing, altered or duplicate markers.

Fast isolated reporter checks (stdlib only, no app imports/dependencies/builds):

```bash
python3 tools/verification/test_cloud_report.py
```

## Original container runner

`tools/verification/run.py` verifies an **explicit, committed integration checkout**.
It never merges task branches. Integrate/review the outbox, history, conformance,
and API changes first, including their Cargo manifest/lockfile changes. The full
runner rejects a checkout missing the default keyring feature or CLI scaffold.
No feature branch is treated as evidence that the integrated build passes.

The host needs Python 3.12+, Git, Bash, and Podman (default) or Docker. Host Cargo,
Python packages, and existing virtual environments are not required or used.

```bash
python3 tools/verification/run.py --source /path/to/integration --dry-run
python3 tools/verification/run.py --source /path/to/integration --source-only
python3 tools/verification/self_check.py

# Full gate, only once runnable app sources are ready and the power gate permits:
python3 tools/verification/run.py --source /path/to/integration --app-ready
# Docker alternative:
python3 tools/verification/run.py --source /path/to/integration --app-ready --engine docker
```

The full invocation requires an explicit `--app-ready` acknowledgement before any
heavy work. A performance power profile alone never grants readiness; there is
no file-existence heuristic or automatic readiness override. Without this flag,
it defers work with exit **75**, even if `--allow-low-power` was supplied.

After readiness is acknowledged, it checks `/sys/firmware/acpi/platform_profile` before building
an image, then again before starting the suite. An active `low-power`,
`power-saver`, or `quiet` profile defers heavy work with exit **75**. An unreadable
profile also defers work; an absent interface is reported and permitted. The
runner never changes the profile. Only an explicitly requested
`--allow-low-power` flag bypasses this gate. Dry-run and source-only are safe
while heavy verification is deferred; neither is a passing Phase 2 test gate.

Source-only exports `git archive HEAD`, checks actual Python/JSON/TOML syntax,
renders synthetic values for Python template syntax, and checks the template
shell script with `bash -n`. It does not install dependencies, resolve Cargo
metadata, build images, compile Rust, or run tests. Tracked edits must be committed;
untracked and ignored files are excluded. This prevents copying a developer's
venv, targets, credentials, or sessions into the verification environment.

## Isolation and resources

Each full run creates a uniquely named image/container, exports committed source
into its own temporary directory, mounts that snapshot read-only, and copies it
into a fresh container `/work`. It does not mount the host home, checkout, old
application, D-Bus socket, keyring, or any real account data. Only the disposable
snapshot and these verification scripts are mounted. `HOME`, `CH_DATA_DIR`, all
`XDG_*` homes/runtime, Cargo and uv caches, and test temp directories live under
`/work`; D-Bus addresses point to nonexistent private sockets. Existing fixtures
use an in-memory SecretStore. Native keyring dependencies are compiled, with no
desktop keyring service or user secrets available to tests.

The container has a read-only root filesystem, no extra capabilities, a PID cap,
two CPUs, 8 GiB memory (no additional swap), and an aggregate 8 GiB `/work` tmpfs
cap. A separate 64 MiB `/tmp` is also capped; test `TMPDIR` is under `/work`.
Use `--cpus`, `--memory-gib`, and `--disk-gib` to request different positive limits.
Tmpfs consumes memory, so exhausting the memory/disk cap is a failure, not a
reason to rerun automatically. Builds disable incremental artifacts and share
only this run's Cargo target/cache. There are no host target/cache volumes.

The recipe pins the inspected official Rust 1.99.0 image by digest, installs
clippy/rustfmt, Python 3.12+ and the native build dependencies (`pkg-config`,
`libdbus-1-dev`, compiler toolchain). uv is copied from its official **0.13.9**
image as documented in the [official uv Docker guide](https://docs.astral.sh/uv/guides/integration/docker/).
The Rust base comes from the [official Rust image](https://hub.docker.com/_/rust).
The runner asserts Rust/uv versions during image build. OS packages, generated
template dependency resolution, and tutorial pytest are not fully locked; the
recipe provides repeatable gates, not a byte-identical offline build. Building
the image and fetching crates/Python dependencies require network access and
remain deferred while the power gate is active.

The container is removed by its own `--rm` lifecycle. Only the runner's own
temporary snapshot is cleaned. Existing containers, images, caches, worktrees,
venvs, and targets are never reused or deleted. The uniquely tagged image and
engine build layers remain in engine storage; their size is **outside** the
runtime tmpfs cap. No automatic image/container prune runs.

## Full gate order

The dry-run prints every command and working directory. Gates stop at the first
failure and do not retry or rerun a suite to conceal failures:

1. Locked workspace metadata and the Rust SDK echo example needed by host tests.
2. `cargo test --locked --workspace`, with default native keyring enabled.
3. `cargo test --locked -p ch-core --no-default-features` as a separate feature
   configuration, followed by workspace/all-target clippy with denied warnings.
4. Only the ignored `host_fake` and `runtime_fake` tests. The normal workspace
   tests skip them, so these integrations execute once.
5. Locked Python SDK/fake dependency sync and their pytest suites.
6. Python tutorial venv plus local editable SDK and pytest; Python tutorial tests.
   Rust tutorial locked tests and all-target clippy.
7. Build the actual `ch` CLI. Run `ch plugin test` against the fake plugin and
   both tutorial manifests, using synthetic offline accounts/secrets/settings.
   The Rust tutorial release binary is copied into its manifest's local
   `target/release` path from the run's shared target directory.
8. Generate both templates through the actual `ch plugin new --no-install`,
   explicitly selecting this snapshot's SDK and synthetic author/name values.
   Run each generated SDK suite once, Rust clippy, prepare manifest executables,
   and run the actual `ch plugin test` on both. Enable their documented auth
   examples and check Python capabilities / Rust clippy afterwards.

`templates/test_templates.sh` is syntax-checked but is not also executed: the
generated-template gates perform its SDK/auth checks using the CLI scaffolder,
avoiding duplicate suite runs. Rust release builds are required by the shipped
manifest entries. All existing locked projects use their lockfiles; generated
projects resolve fresh dependencies inside the disposable container.

## Results and logs

Exit **0** means all requested gates passed (or the explicitly selected dry-run /
source-only completed). Exit **2** reports runner/setup/source syntax errors;
**75** means readiness or power deferral; **130** means interruption. Subprocess failure codes
are preserved, including image build and test failures. Each gate announces its
name before executing; a failed suite reports the exact gate and stops.

The runner prints the integration commit and a fresh `ch-phase2-logs-*` directory
outside its disposable snapshot. `build.log` and `suite.log` stream both stdout
and stderr to the terminal and host files, so failed-stage output survives
container removal without an output mount. These synthetic verification logs
are retained on success or failure; remove only the reported log directory when
it is no longer needed. Readiness/power deferral before image build creates no log folder.

The lightweight self-check uses a synthetic Git checkout and fake container
engine to prove that an image-build failure returns its original exit status,
retains output, skips the suite, and cleans only its own snapshot. It also checks
that readiness is required and low-power requires an explicit override without
changing the profile.
