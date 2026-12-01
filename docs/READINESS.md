# Release readiness

Status: in progress. The continuous delivery goal remains active until the agreed
Telegram/MAX application is ready or the owner explicitly stops it. A green
intermediate CI run closes a checkpoint, not this goal.

Latest verified production source: `f163e4a`, public
`0c917040021050071b88de481d68e7dd9aac902c`,
[Verify46598782761](https://github.com/C0fuge/66640debf9f91471/actions/runs/46598782761).
Both required jobs passed compact evidence checks, including regular mode755
ELF64 binaries: contact-hub 103234584 bytes and ch 22203640 bytes. All 856
committed build sources, modes and inventory matched the staged merge before
promotion status documentation updates. UI439 / SDK127 / fake9 / MAX278 /
Telegram1883, ch-app531 and required Rust/Clippy/build/D-Bus/no-default/integration/
browser/WebKit VP9 alpha gates passed. New English desktop and EN/RU375 invite
captures were inspected; the final change simplified a Rust validation guard.

App95/nativeTelegram84/120 (36 pending), API1.3/schema15 adds transient observation,
explicit reuse and confirmed replacement of an existing self-owned permanent
group invite link. Exact original rights, one-use fresh proofs, bounded lifetime,
shared admission, strict replacement acknowledgement and readback are required.
Links stay out of durable caches and action receipts. Missing-link creation and
other invite types remain unfinished; real-account behavior is not verified.

The previously verified App93/native83 checkpoint added a fresh whole-
supergroup slow-mode view and explicitly confirmed setter. Known Off is distinct
from unknown; the eight advertised intervals are 0, 5, 10, 30, 60, 300, 900 and
3600 seconds. A current creator or ban-users admin observation, original peer/
self/run/capabilities, one-use fresh proof, shared account admission and exact
readback are required. Basic groups are not migrated and topics are not silently
retargeted. Ordinary members remain read-only in this conservative subset.
Pending/unknown group receipts and drafts survive remounts; unknown actions are
never automatically replayed. Other clients can race a write; there is no server
CAS or isolated mutation guarantee.

Group title/about, manual folders, finite timed mute/unmute and conservative
auto-delete controls remain verified. Full Telegram permissions, forever/inherited
reset, scheduling creation, TGS GUI animation, dynamic folder rules, remaining
client features, desktop lifecycle, backup/import/export, packaging/performance
and real-account acceptance remain unfinished. MAX continuation remains
unsupported. A prior isolated GC timeout passed later with its cause unproved;
scheduled fixture seeds use one canonical-writer transaction. Counts are not
readiness percentages. The 04:00 MSK quota check reported 7% weekly use, below
the owner's 40% stop threshold.

Candidate App97/nativeTelegram85, API1.3/schema15 adds three ordinary-member
default permission switches: invite users, pin messages and change group info.
Source reviews are closed; full cloud verification and new UI capture inspection
are pending. Actual received mask evidence gates writes, preserving all other
pinned flags and the original zero date; missing evidence is read-only. Granular
sending, broader peer types and individual permissions remain follow-up. This
candidate does not change the verified baseline above.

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
