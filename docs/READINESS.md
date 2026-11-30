# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `60f09f6`, public
`a5c03790b07650a193b788f9ed0c1e1830175f2e`,
[Verify46337020343](https://github.com/C0fuge/66640debf9f91471/actions/runs/46337020343).
770 workspace tests and all required native/no-default/Clippy/build/conformance
checks passed; exact617 committed sources/modes/inventory, actual regular755 ELF
binaries and64 browser screenshots were checked (30 changed/new actually viewed).
UI188 SDK97 fake9 MAX272 Telegram574 and all eight browser scenarios passed.
Conformance144 passed/0 failed/72 skipped does not claim exercised skipped support.
App49 and Telegram52/120 (68 pending) include forum management, exact cached
search/navigation, global RU/EN preferences, fourteen named palettes, eight accents
and original-owned ordinary message actions. Counts are not release percentages.

The current isolated App63/Telegram64 candidate combines original-owned poll/
reaction metadata, preview navigation, user/common-chat/blocking/contact controls,
account session controls, saved image/audio/video viewing, bot command/reply
previews and explicit message reader/translation panels (ADR0036–0044).
All counts remain conditional. The preceding App61/Telegram62 source passed
UI267 SDK97 fake9 MAX272 Telegram826 and all eight Chromium scenarios in
Verify46354486564. Its separate real WebKit gate passed image decoding, raw binary
IPC-to-Blob audio/video metadata/play/seek/dispose/Close and exact range probes.
Its workspace still failed fourteen App tests, so no full gate or promotion is
claimed. Prepared corrections address native Timestamp fixture encoding and
real Core writer transactions. Additional fixture corrections observe committed
status-ingest and actual descriptor-capacity release; they remain unverified in
runtime. A shared spoiler-formatting fallback is corrected in source. New
reader/translation source and lifecycle checks remain subject to independent
review and one complete exact-source gate.
The whole application remains unfinished.
Detailed history: [BUILD_PLAN.md](BUILD_PLAN.md).

| Area | Release status | Required result |
| --- | --- | --- |
| Core/plugin/SDK foundations | Implemented; ongoing regression gate | Preserve ownership, transport, idempotent ingest, honest unknown outcomes and compatibility. |
| File selection/send/download/save | Bounded single-file flows and lifecycle verified | Source and Ready reclamation, actual native observations/descriptor closure, durable delivery history and quota settlement are integrated. Remaining media/album/client features belong to the parity inventory. |
| Reference index | Extraction/backfill primitives and live negative checks verified | Bounded initial historical backfill is integrated into actual Core lifecycle; complete current coverage and exclusive consistency remain prerequisites for physical reclamation. |
| Telegram parity | Partial | Close the pinned method/feature matrix and matching UI, including remaining media/creation/sticker/folder/topic and related client features. Method count is not UI readiness. |
| MAX parity | Partial | Complete history continuation and the remaining pinned client features; retain acknowledged-only mutations and honest unsupported/unknown states. |
| Thread/composer/media UX | Partial | Complete the agreed inventory in REBUILD_PROMPT sections6/9 with paired backend capabilities, keyboard/accessibility and responsive checks. |
| Themes/settings/i18n | Appearance and RU/EN verified; broader settings incomplete | Preserve explicit-save preferences and accent-only colors; finish remaining settings. Both message directions stay left-aligned. |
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
