# Contact Hub development

Development runs locally. This public repository is a sanitized source mirror;
GitHub Actions runs only builds, tests and artifact packaging. No API key,
provider login, cloud coding job or Anvil transcript is part of CI.

Read docs/CLOUD_HANDOFF.md, .github/cloud-tasks.md and docs/cloud-progress.md for
the source checkpoint and remaining work. Do not claim a test passed from a
historical local note; use the workflow result for the tested commit.

Keep platform/account threads separate. Incoming and outgoing bubbles are both
left-aligned. An accent recolors accent tokens only, never backgrounds or bubbles.
Use synthetic data and temporary CH_DATA_DIR/HOME/XDG paths with MemorySecretStore.
No real account access, messenger sessions, .env, databases, credentials or host
keyring state may be published or used in CI.

The plugin protocol, schemas, generated protocol types, DB schema/migrations and
CoreClient are frozen. An evidence-backed extension proposal and review precede
contract changes. Keep unsupported and unverified platform features explicit.
Primary API sources and exact pinned library versions are required for audits.

Run meaningful checks for coherent source batches; avoid repeating full suites
after every edit. Heavy builds normally run in GitHub Actions. Any explicitly
authorized local fallback must keep power-saver unchanged and use one compile
job, CPUQuota=40%, MemoryMax=4G, low CPU/I/O priority. Never change power profile.

# Verification and context budget

- Keep application feature work paused until the user resumes it explicitly.
- Read `docs/verification.md` for the compact CI report command. Start with that
  report, not full logs, artifact dumps or repeated model-driven status polling.
- Let `cloud_report.py --wait` wait internally when waiting is authorized. A pending,
  missing or invalid report is never success. Do not rerun passing suites without
  a new change, failure or concrete unresolved concern.
- Full logs stay in files. Read only the failed step and its bounded error excerpt;
  expand the relevant part only when the excerpt cannot explain the failure.
- Existing browser tests check behavior, geometry, focus and hit areas. Manually
  inspect new/changed UI and concrete visual failures; do not repeatedly inspect
  every screenshot or unchanged theme after backend/test-only changes.
- Delegate self-contained implementation chunks with short briefs. Use one focused
  independent review for risky changes. After its findings are closed, do not repeat
  the same full source review in the parent session.
- Batch coherent features before the required final CI. Keep scripts and reports
  responsible for mechanical checks; reserve model reasoning for decisions and
  specific failures. Do not design several future features while a batch is pending.
- Preserve real data/sessions, the legacy application, VPN and intentional power
  settings. Heavy application builds/tests remain in Actions.
