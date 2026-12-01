# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `2b374a3`, public
`34d9ffb8a350d1a3051b56a09b5dcfe7fad2ec5a`,
[Verify46571820713](https://github.com/C0fuge/66640debf9f91471/actions/runs/46571820713).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 101313344 bytes and ch 22203640 bytes. All 823
committed build sources, modes and inventory matched before promotion status
documentation updates. UI405 / SDK127 / fake9 / MAX278 / Telegram1524,
ch-app505 and required Rust/Clippy/build/D-Bus/no-default/integration/browser/
WebKit VP9 alpha gates passed. New English/Russian 375px folder captures were
inspected; subsequent changes only corrected test fixture synchronization.

App88/nativeTelegram80/120 (40 pending), API1.3/schema15 adds explicit manual
folder creation, rename, delete and membership deltas. Fresh complete original
snapshots, bounded issued identities, per-account serialization, confirmation and
exact readback are required. Shared/default/dynamic folders remain protected;
unavailable members and exclusions are preserved. Pending and unknown receipts
survive panel/account remounts without replay. There is no server CAS or atomic
new-ID reservation: another client can race an edit or allocate the same ID.

Finite timed mute/unmute and conservative auto-delete controls remain verified.
Forever/inherited reset, full Telegram rights/preset guarantees, scheduling
creation, TGS GUI animation, dynamic folder rules, other remaining client features,
desktop lifecycle, backup/import/export, packaging/performance and real-account
acceptance remain unfinished. MAX continuation remains unsupported. A prior
isolated GC timeout passed later with its cause unproved; scheduled fixture seeds
now use one canonical-writer transaction to avoid the diagnosed competing-writer
setup. Counts are not readiness percentages. The 04:00 MSK quota check reported
7% weekly use, below the owner's 40% stop threshold.

Candidate ADR0058 (App91/native82) adds fresh group/channel title/about views
and separate explicit setters. Native/App peer reviews and the focused UI review
are closed; runtime evidence is pending. Ordinary members remain read-only in
this conservative subset. Existing cached values do not grant editing authority;
unknown receipts are retained and never automatically retried.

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
