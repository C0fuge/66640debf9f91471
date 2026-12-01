# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `4ede2e3`, public
`65164f8fc55250af51387fef9436884c709a01df`,
[Verify46539409296](https://github.com/C0fuge/66640debf9f91471/actions/runs/46539409296).
Compact evidence checked both jobs and real regular755 ELF64 binaries; exact812
build sources/modes/inventory match. UI388 SDK127 fake9 MAX278 Telegram1428,
ch-app493 and required Rust/Clippy/build/D-Bus/no-default/integration/browser/
WebKitVP9alpha gates passed. One new RU375 scheduled capture was inspected.
An old file-GC timeout passed one same-SHA retry; its cause remains unproved.

App82/nativeTelegram75/120 (45pending), API1.3/schema15 includes chat-wide scheduled
queue inspection and selected edit/reschedule/delete/send-now (ADR0055), no History
ID collision, no automatic retry after unknown. Scheduling creation remainsdeferred.
MAX newest-read actual cancellation/admission lifetime is verified; continuation
remainsunsupported. TGS GUI animation, remaining client/folder features, desktop
notifications/tray/lock, backup/import/export, packaging/performance and real
acceptance remainunfinished. Counts are not readiness percentages. Owner's04:00MSK
40% consumed-quota checkpoint staysactive.

Candidate ADR0056 (App83/native76) adds finite timed mute/unmute and whole-chat
auto-delete settings, using fresh notification snapshots and conservative current
rights. Mixed device sounds remain read-only; inherited effective mute is unknown.
Forever/inherited-reset writes and broader rights/preset guarantees are not claimed.
Source peer reviews are closed; full cloud verification remains required.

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
