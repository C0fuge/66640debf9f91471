# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `2eec806`, public
`442197376a4c571cf192aab1cc4af6a412816140`,
[Verify46362253351](https://github.com/C0fuge/66640debf9f91471/actions/runs/46362253351).
926 workspace tests and all required private-D-Bus/no-default/Clippy/build/fake
integration gates passed; exact711 build sources/modes/inventory and actual755 ELF
binaries checked. The separate native WebKit gate passed image decode, bounded raw
binary IPC-to-Blob audio/video playback/seek/disposal and exact206 probes. UI295,
SDK97, fake9, MAX272, Telegram1015 and all8Chromium scenarios passed. All87 PNGs
compared;32 changed images viewed; two new sticker screens fully reviewed in the
preceding retry and unchanged. Conformance145/0/71 does not claim skipped support.

App65 and Telegram66/120 (54 pending) now include ordinary sticker metadata and
explicit favorite Add/Remove confirmation (ADR0045), preserving prior owned message
controls/discovery/media/forums/preferences. Original receipts expire with their
actual ownership; unknown outcomes do not trigger replay. This is not yet a visual
sticker picker, animation, thumbnail UI, sticker sending or pack editing.

Folder API1.3/schema13 foundation and read-only Stage1 (ADR0046/0047) are isolated
accepted work with three agents; they have not passed the full cloud gate. Dynamic
matching, other client features, notifications/tray/lock, backup/import/export,
packaging/performance and actual account/desktop acceptance remain unfinished.
MAX continuation still lacks authoritative pinned native evidence.
The whole application and its continuous delivery goal remain unfinished.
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
