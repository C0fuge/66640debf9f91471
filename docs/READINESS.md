# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `f5fcb0125a2395505c23f70778ff350e9da3bc0c`,
public `8f46ee7e25afd480b6089594d03f07af88679fc8`,
[Verify46368050005](https://github.com/C0fuge/66640debf9f91471/actions/runs/46368050005).
966 workspace tests and all required private-D-Bus/no-default/Clippy/build/fake
integration gates passed; exact729 build sources/modes/inventory and actual755 ELF
binaries checked. Native WebKit passed image decode, bounded raw binary IPC-to-Blob
audio/video playback/seek/disposal and exact206 probes. UI309 SDK127 fake9 MAX272
Telegram1067 and all8Chromium scenarios passed. All89 PNGs compared;30 changed
images viewed in five sheets, no new/missing. Folder RU375 unchanged after its
full prior review. Conformance144/0/72 does not claim skipped support.

App68 and Telegram67/120 (53 pending), API1.3/schema13 now include read-only folder
definitions, explicit guarded native refresh and partial cached membership tabs
(ADR0046/0047), preserving earlier owned media/actions and sticker favorites.
Category-dependent matches remain unknown; folder writes/full dynamic matching
are unfinished. Static sticker thumbnail viewing (ADR0048) is assembled separately,
not yet fully verified; sending, animation and pack editing remain pending.
Other client features, notifications/tray/lock, backup/import/export, packaging/
performance and actual account/desktop acceptance remain unfinished. MAX history
continuation still lacks authoritative pinned native evidence. The whole app and
its continuous delivery goal remain unfinished.
The next isolated candidate (App71/TG68, schema14, still API1.3) combines explicit
static sticker viewing and one-attempt composer sends with durable local receipts.
It passed scoped source review; full paired runtime verification is pending.
The previous preview run passed UI/Python/Chromium/native WebKit but failed an older
file-send test timeout, whose exact-state diagnostic preserves all original checks.
No verified release or complete restart-visible sticker history is claimed here.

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
