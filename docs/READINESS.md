# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `93b37ab`, public `679fdc2`,
[Verify46324321750](https://github.com/C0fuge/66640debf9f91471/actions/runs/46324321750).
685 workspace tests and all required native/no-default/Clippy/build/conformance
checks passed; exact571 sources, actual ELF binaries/summaries and36 screenshots
compared/checked. UI127 SDK89 fake9 MAX272 Telegram497 and eight browser scenarios
passed. App41 integrates own/sender profiles, pinned/shared-media discovery and
member lists; Telegram49/120 (71 pending). Native topic listing is verified; its
usable cache/picker App43 remains a separately reviewed candidate. App45 global
appearance/RU-EN preferences are in an isolated following batch, not production.
Pinned navigation, remote preview media IO and member management/search remain
pending. Folder matching still needs its precise amendment. Basic replies and
managed file lifecycle remain verified. The whole application is unfinished;
method/operation counts do not express a completion percentage.
Current combined candidate also includes reviewed cached-message search and exact
history navigation (App46, ADR0032). The preceding App45/topic43 source passed709
workspace tests, native portal/no-default/Clippy/build/conformance in the Rust job
of Verify46327593023; its quick job stopped at an old unformatted count assertion.
Exact localized BigInt assertions are corrected. The reviewed search layer and
those corrections now require one full gate on their exact combined source;
neither App43/45 nor App46 is promoted based on partial jobs.
The following reviewed candidate adds ordinary forum create/edit/pin (App49,
Telegram52/120) under ADR0033, plus SDK malformed-result failure without changing
Empty object-extension compatibility. All three implementation layers and paired
reviews are committed; runtime verification is pending. The App46 source passed
725 workspace cases and the complete Rust gate in Verify46329435314; successive
browser runs exposed responsive composer/search issues now fixed with real short-
screen/crowded-state checks. No candidate is promoted from partial jobs.
Detailed history: [BUILD_PLAN.md](BUILD_PLAN.md).

| Area | Release status | Required result |
| --- | --- | --- |
| Core/plugin/SDK foundations | Implemented; ongoing regression gate | Preserve ownership, transport, idempotent ingest, honest unknown outcomes and compatibility. |
| File selection/send/download/save | Bounded single-file flows and lifecycle verified | Source and Ready reclamation, actual native observations/descriptor closure, durable delivery history and quota settlement are integrated. Remaining media/album/client features belong to the parity inventory. |
| Reference index | Extraction/backfill primitives and live negative checks verified | Bounded initial historical backfill is integrated into actual Core lifecycle; complete current coverage and exclusive consistency remain prerequisites for physical reclamation. |
| Telegram parity | Partial | Close the pinned method/feature matrix and matching UI, including remaining media/creation/sticker/folder/topic and related client features. Method count is not UI readiness. |
| MAX parity | Partial | Complete history continuation and the remaining pinned client features; retain acknowledged-only mutations and honest unsupported/unknown states. |
| Thread/composer/media UX | Partial | Complete the agreed inventory in REBUILD_PROMPT sections6/9 with paired backend capabilities, keyboard/accessibility and responsive checks. |
| Themes/settings/i18n | Pending release verification and completion | Finish settings, Russian/English, theme controls and persistence; accents affect accents only; both message directions stay left-aligned. |
| Notifications/tray/app lock | Pending | Implement and verify desktop lifecycle, notification controls and locking without interrupting required sync. |
| Backup/restore/export/import | Pending | Isolated meaningful tests, WAL-safe backup/restore and a reviewable legacy import/switch-over procedure. |
| Packaging/performance | Development binaries build | Produce an installable release and verify clean install/update/start/close with isolated data; profile within resource constraints. |
| Real accounts/desktop acceptance | Not performed | Prepare concrete checks first; actual sign-in/session/data actions require appropriate owner participation/authorization. Never use real accounts as synthetic fixtures. |
| Legacy switch-over/deletion | Not authorized in this work stage | Preserve old data/sessions. Import/session copy, backup and actual verification must precede any separately authorized deletion. |

Scope remains the agreed Telegram/MAX feature set. WhatsApp/Discord are later
work, not substitutes for finishing the first two. Chats remain per platform.
No hidden cloud coding agents or local heavy builds are required: use actual
available tools, keep power-saver/VPN intact, and run heavy verification in Actions.

Genuine directory ownership is now bound to the actual Core; active scoped
filesystem descriptors retain its real kernel lock through actual close.
The reference writer with a reserved inline FULL slot and actual bound reader
exclusion are verified. Point inspection grants no later cleanup permission.
Schema9 retains exact uncertain journal identity only as negative history; it
never frees resources or resumes work. Actual locked pre-Host negative startup
and sticky visible storage-failure fencing are verified. Actual Ready and
consumed Source retirement passed full cloud gates with real unlink/fsync/FD
closure and exact catalog/charge settlement, and are integrated. Unknown delivery,
missing canonical evidence and cold restored records remain retained; metadata
alone never authorizes physical cleanup.
Initial backfill is verified metadata only; it is never filesystem or reader-
closure authority.
