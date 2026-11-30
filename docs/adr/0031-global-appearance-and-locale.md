# ADR 0031: global appearance and RU/EN preferences

Status: primary review accepted for isolated implementation, 2026-11-30.
Promotion requires complete topic-picker verification, which may share the final
full gate on the exact combined source. Existing global settings
storage is used; no migration, plugin/SDK contract, account settings or system
preferences change. This is application UI configuration, not chat mutation.

Add exactly TWO App operations (CoreOperations45):
getAppPreferences({}) and saveAppPreferences({expectedRevision,preferences}).
Both return `{revision:decimalString,preferences:AppPreferences}`. Preferences has
exactly FIVE REQUIRED fields: theme:dark|light, accent:RGB string,
incomingBubble:RGB string|null, outgoingBubble:RGB string|null, locale:en|ru.
RGB is exactly # plus six hex digits, normalized lowercase. Null bubble override
uses that theme's default. No CSS, URLs, paths, opacity, fonts, arbitrary keys,
account IDs or ext. Strict unknown-field rejection and a document below1KiB.

Use only global settings key app.preferences.v1, document
`{version:1,revision:u64,theme,accent,incomingBubble,outgoingBubble,locale}`.
Revision is canonical unsigned decimal on App wire, never JS Number; reject
overflow instead of wrapping. Missing row reads defaults without writes:
revision0,dark,accent#9dd6c4,bubbles null/null,locale en. Within ONE transaction
check expected revision, increment and replace only this key; stale revision is
conflict. Preserve unrelated settings and accounts. Invalid JSON/value/version
fails and leaves stored data untouched; UI may use safe defaults but Save stays
disabled until a successful authoritative read. Never downgrade future versions.

Use a small actual owned preferences worker, one admitted save/no waiting queue
and bounded reads; retain DB/DirectoryLifetime through actual blocking completion.
Close admission and drain before Core teardown even after caller loss. Reuse
existing ownership patterns without importing outbox/reply/file authority or a
new generic framework. Enforce App/Core stop/storage failure inside real work.
Emit App-only `{kind:"preferences"}` only after actual commit; extend native/dev
change validation. It is not account/run invalidation. Do not restart native reads,
clear conversations/drafts or cancel active jobs because preferences changed.
Lost Save response requires rereading actual revision/value, never optimistic
success or automatic stale replay. Restore defaults edits the draft then uses
the same explicit Save. Cancel restores the latest committed preferences, not a
stale opening snapshot; concurrent saves retain draft and require reread.

Add App settings entry with zero accounts/offline. Complete light/dark token maps
must replace hardcoded component neutral surfaces where necessary. Accent changes
ONLY accent-drawn tokens (buttons, focus, links, selection accents, badges/ticks/
section accents). Window/rail/surfaces/chat canvas and BOTH bubble fills stay
identical on accent change. Bubble overrides affect only their own bubble fill;
decouple thread-avatar from --bubble-in. BOTH directions remain left-aligned.
Derive readable foreground ink from actual fill; verify light/dark/black/white
contrast. No whole-palette hue shifting or implicit native/system-theme changes.
Live preview is local UI draft state, actual persisted snapshot remains separate.

Use a small typed RU/EN catalog/provider and locale-aware Intl, no new i18n
package. Raw status enums must remain separate from localized labels/online-dot
logic. The RU selector may be exposed ONLY after ALL reachable application-owned
static controls, dialogs, status/error notices and date formatting are translated.
Do not claim full RU for shell-only translation. Platform/user content (messages,
names/bios, schema-provided connector text) remains literal data, never generic
machine-translated. Existing notices must change display language without clearing
user drafts or reissuing operations; use structured/static catalog rendering,
not translating arbitrary native payloads. Preserve full i64/u64 precision.
Native dialog titles owned by this app should follow locale without changing IO
parameters or permission provenance. Default EN preserves existing behavior.

Split UI catalog namespaces/files to avoid concurrent builder edits. Never change
thread/account/client keys on theme/locale changes. Preserve selected forum topic,
text/reply/ready-file captions and active unknown-result/recovery state. Preference
watch registration precedes reads; actual save commit events may coalesce reread
without discarding their own valid reply or losing a concurrent committed value.
No auto save, background native polling or network side effects.

Tests: defaults/no writes, exact values/CAS/u64/overflow, corrupt/future rejection,
other-key preservation, actual save caller loss/stop/shutdown/storage failure;
provider validation/late read/conflict/lost save/recovery/cancel/latest commit.
Browser zero-account settings, both themes and RU/EN reachable dialogs, long labels,
mobile/keyboard, locale dates and live old notices. Computed styles prove neutral
surfaces+bubbles unchanged by accent, only selected bubble changes, equal left
edges, readable controls and independent drafts/selected topic/active file jobs.
Portable backup later includes this DB row; no fake backup/export control now.
All dependency/Rust/browser checks stay in Actions. No actual user data/system
power/VPN setting changes or local heavy builds.
