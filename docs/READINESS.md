# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `e3a69b8` (production fixes `dc4fad5`),
public `fff1d6eb34fd431db2d6f32daa3772a2aaec17c6`,
[Verify46529385108](https://github.com/C0fuge/66640debf9f91471/actions/runs/46529385108).
Compact evidence passed both jobs and real regular755 ELF64 binaries; exact800
build sources/modes/inventory match. UI377 SDK127 fake9 MAX272 Telegram1372 and
all required Rust/Clippy/native build/D-Bus/no-default/integration/browser gates
passed. Actual native VP9 alpha pixels, Play/Pause/seek/loop/Close passed; one new
RU375 video capture was inspected without repeating old screenshots/logs.

App78 and Telegram71/120 (49pending), API1.3/schema15 include explicit ordinary
VIDEO sticker loading and playback using original-owned clip proofs and bounded
WebM validation (ADR0054), preserving pack discovery/search/install/remove.
TGS GUI animation, other client features, full folder matching/writes,
notifications/tray/lock, backup/import/export, packaging/performance and actual
account/desktop acceptance remain unfinished. MAX history continuation still lacks
pinned native evidence. Counts are not readiness percentages. Owner resumed under
low-spend scripted verification and a04:00MSK40% quota checkpoint.

Candidate ADR0055 (App82/native75) adds explicit chat-wide queue inspection and
one selected scheduled edit/reschedule/delete/send-now attempt. Creation remains
deferred; scheduled IDs never enter ordinary History. Native/App peer reviews are
closed; UI capability finding is corrected before the first full gate. MAX actual
newest-read cancellation lifetime hardening is included in that gate. This batch
is not promoted or claimed verified from source checks.

Detailed history: [BUILD_PLAN.md](BUILD_PLAN.md).

| Area | Release status | Required result |
| --- | --- | --- |
| Core/plugin/SDK foundations | Implemented; ongoing regression gate | Preserve ownership, transport, idempotent ingest, honest unknown outcomes and compatibility. |
| File selection/send/download/save | Bounded single-file flows and lifecycle verified | Source and Ready reclamation, actual native observations/descriptor closure, durable delivery history and quota settlement are integrated. Remaining media/album/client features belong to the parity inventory. |
| Reference index | Extraction/backfill primitives and live negative checks verified | Bounded initial historical backfill is integrated into actual Core lifecycle; complete current coverage and exclusive consistency remain prerequisites for physical reclamation. |
| Telegram parity | Partial | Close the pinned method/feature matrix and matching UI, including remaining media/creation/sticker/folder/topic and related client features. Method count is not UI readiness. |
| MAX parity | Partial | Complete history continuation and the remaining pinned client features; retain acknowledged-only mutations and honest unsupported/unknown states. |
| Thread/composer/media UX | Partial | Complete the agreed inventory in REBUILD_PROMPT sections6/9 with paired backend capabilities, keyboard/accessibility and responsive checks. |
| Themes/settings/i18n | Named palettes, accents, bubble overrides and RU/EN verified; remaining controls pending | Finish settings, Russian/English, theme controls and persistence; accents affect accents only; both message directions stay left-aligned. |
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
