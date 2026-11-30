# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `4d519216334a1d525a99f0a2726b2a7d1f4d9e88`,
public `edd257a8b7ac8c1b121ff7edcf04dafa5650628e`,
[Verify46521347035](https://github.com/C0fuge/66640debf9f91471/actions/runs/46521347035).
Compact automated evidence passed both jobs, required log/success summaries and
regular755 ELF64 x86-64 binaries; exact788 build sources/modes/inventory match.
UI369 SDK127 fake9 MAX272 Telegram1351 and all required Rust/Clippy/native build,
D-Bus/no-default/integration/browser/WebKit gates passed. Four new desktop/RU375
search/install captures were inspected; unchanged screenshots were not re-reviewed.

App77 and Telegram70/120 (50pending), API1.3/schema15 include original-associated
pack discovery, explicit literal pack search and guarded desired-state install/
remove (ADR0052/0053), preserving prior features. Install confirms target state only;
Telegram may archive older packs. Unknown outcomes never authorize automatic retry.
Animation/video-sticker playback, other client features, full folder matching/writes,
notifications/tray/lock, backup/import/export, packaging/performance and actual
account/desktop acceptance remain unfinished. MAX history continuation still lacks
pinned native evidence. Counts are not readiness percentages. Owner resumed under
low-spend scripted verification and a04:00MSK40% quota checkpoint.

Candidate ADR0054 (App78/native71) adds explicit ordinary VIDEO playback with
original-owned clip proof and strict VP9 WebM validation. It remains unverified
until the combined cloud gate proves actual alpha pixels and native playback/
seek/loop/Close. TGS GUI animation remains unfinished.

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
