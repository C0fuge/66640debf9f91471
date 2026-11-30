# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `16b10af472d12ee968839401b43cd494f9ff970c`,
public `6501bd25a3ae72102db56e2191766a972f13fc5b`,
[Verify46381642328](https://github.com/C0fuge/66640debf9f91471/actions/runs/46381642328).
1013 workspace tests, actual private D-Bus/no-default Core304/Clippy/build/fake
integration gates passed; exact757 build sources/modes/inventory and regular755
ELF binaries checked. Native WebKit retained image decode, bounded binary IPC-to-
Blob audio/video playback/seek/disposal and exact206 probes; added actual purpose-
issued static sticker thumbnail decode/probe/Close/404. UI336 SDK127 fake9 MAX272
Telegram1172 and all8Chromium scenarios passed. All93 PNGs compared;35 changed
images viewed in six sheets, no new/missing. Desktop send confirmation and RU375
unchanged from prior full review. Conformance146/0/74 does not claim skipped support.

App71 and Telegram68/120 (52 pending), API1.3/schema14 include selected static
sticker preview and one-attempt ordinary sends with durable original admission
receipts (ADR0048/0049), preserving folders/owned media/actions/favorites. Unknown
outcomes never authorize resend. Live composer retains original unresolved check
identities; restart-visible receipt enumeration is not yet released.
The next isolated candidateApp74/schema15 (ADR0050/0051) adds installed-pack reads
and offline cached receipt history; source review is complete, runtime gate pending. Native/App/UI and browser changes
are assembled on verified App71; migration15 is index-only.
Animation/pack management, full folder matching/writes, other client features,
notifications/tray/lock, backup/import/export, packaging/performance and actual
account/desktop acceptance remain unfinished. MAX history continuation still lacks
authoritative pinned native evidence. Whole app and continuous goal are unfinished.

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
