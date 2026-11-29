# ADR 0030: usable cached forum topic selection

Status: primary review accepted for isolated implementation, 2026-11-30.
Depends on complete verification of the combined profile/media/member/native-topic
batch. No frozen plugin API/schema or database migration is added.

Add TWO clear App reads (CoreOperations43), rather than a hidden addressed-list
mode: `listChatTopics({thread,source,limit,cursor})` and `getChatTopic({thread})`.
List uses parent topicId:null, source cache|remote, limit1..100 and required
nullable nonempty opaque cursor up to4096 bytes. Get requires an actual non-null
topic ID and returns exactly one cached TopicSummary, or failure if missing/gone.
Get never calls the plugin. Both require an existing ordinary group with observed
is_forum=true; no fabricated topics for DMs or unproved forums. Add REQUIRED
nullable isForum to existing ChatSummary, projected from ConversationRow.is_forum.
Cached reads work offline without live topics capability; ghost permits all reads.

List returns `{thread,source,items:TopicSummary[],nextCursor:string|null}`. Summary:
thread (actual parent account/chat plus non-null topicId), title:string,
iconEmoji:string|null, iconCustomEmojiId:string|null, iconColor:number|null,
isGeneral/pinned/closed/hidden:boolean, unreadCount/unreadMentions/unreadReactions
as canonical nonnegative decimal strings, lastMessageAt:signed i64 decimal|null,
lastMessagePreview:string|null. Required nullability is exact. iconColor is
renderable RGB0..0xffffff or null. No rowKey, draft, raw ext, paths, native hashes,
History context or future write permission. Cache booleans/counts include stored
on-create defaults: label them cached, never a fresh complete server snapshot.

Cache list uses a bounded SQL keyset page (pinned desc, last_message_at desc with
explicit null handling, unique row ID tie-break); never list all then slice. The
cache ordering is local; remote pages retain native page order. Cursors are source,
parent and ORIGINAL Accounts-observation bound. Use small private bounded logical
cursor contexts if needed (at most128 active contexts, monotonic expiry/pruning,
no durable token or held storage lease/directory/Host handle); compare the actual
captured observation, not SQL birth metadata alone. Full context capacity/expiry
fails honestly requiring Refresh. Cursor strings are pagination only: every
request independently acquires and validates actual original storage permission.
Do not invent a general authorization or job framework.

Remote list calls only frozen topics.list/current topics capability. Capture
original Accounts observation before metadata/network, original Host run/caps,
and exact conversation row/birth/kind/isForum. No lease crosses RPC. Validate
whole page/scope/unique non-local IDs/cursor, bounded text and DB integer ranges
BEFORE any cache changes: optional u64 counters must fit i64, never wrap via as.
Strip incoming draft and ext, preserve unseen topics and all independent drafts.
Actual partial metadata must be materialized before rows become selectable.

Use existing Core ingest path, not the pinned read transaction as a writer.
Add narrow apply_topics_page_owned analogous to apply_history_page_owned: checks
inside actual transaction and immediately before commit for original generation,
run/caps/stop and exact parent identity. Never complete:true, delete unseen rows,
create foreign/stub destinations or ingest returned preview Message objects.
Retain actual original binding/job/directory in Core::ingest().with_ingest callback;
publish committed Applied through existing bus only after success. Return actual
cached rows for the native IDs/order under the same original observation. No
message/media/reference authority or physical cleanup permission is created.
Reuse the actual shared FOUR owned jobs and Host settlement/metadata drain.

UI adds a Topics picker for known forums, cached first/offline, explicit remote
Refresh and source-aware Load more,32 rows/eight pages/256 visible. Distinguish
cached metadata, unknown/unavailable, local cap, error and actual page end. Watch
before reads; discard late owner/account/run/source/close replies and retain
actual pending admission until settlement. No native draft import, read receipt,
typing, editing, pinning or complete-inventory claim from opening the picker.

Keep parent chat selection separate from selected topic ID/summary in App state;
reconcile parent against whole-chat listChats, and use getChatTopic to revalidate
selected metadata on relevant changes, without dropping valid selection whenever
listChats refreshes. Missing/gone/non-forum selected topic returns to Whole chat.
Expose Whole chat/back and topic title with parent context. Select only real
cached rows; ordinary existing History/composer handles that exact topic ThreadKey.
Parent canPost:false OR topic.closed disables sending; otherwise retain the
parent's nullable canPost, never invent true. Existing text/reply/file ledgers stay
keyed by full thread; do not move/clear their drafts. Long names/mobile/keyboard
work without numeric debug IDs or icon downloads.

Required checks: bounded DB pages/null/ties/overflow; actual remote partial ingest
preserves unseen topics/drafts, rollback on foreign/overflow/owner/run/parent
replacement, no complete/deletion/receipt, real native cancelled/drop/shutdown and
metadata drain; cache/Get offline and missing topic. UI unit/browser: actual topic
History/composer, parent refresh keeps selection, whole/topic/other-account text/
reply/file independence, closed topic, stale source/cursors/watch, desktop/mobile.
All dependency/Rust/browser gates remain cloud-only. No real accounts/sessions/
legacy data or power/VPN changes. Implement only after this concrete review;
expansion needs primary review.

## Cache-change event clarification before implementation

Actual partial materialization publishes its committed TopicsUpserted before the
RPC reply. It MUST NOT masquerade as an account/run lifecycle change: otherwise
this read would invalidate every successful response it just produced. Add the
narrow App-only change `{kind:"topics",accountId,chatId}` for TopicsUpserted;
account/status/run/reset/inventory changes retain their existing strict kinds.
No plugin/SDK event or schema changes. Native and dev adapters validate/preserve
this exact cache event. Existing generic account metadata/history/chat readers
must also reload for matching topics events, preserving prior refresh behavior.
The topic picker updates cached/selected metadata on topics events, but does not
discard its pending remote reply solely because of that cache notification.
Original account/run/capability changes still invalidate every pending result.
Never ignore all account events while a read is pending, suppress committed bus
events, infer owner validity from metadata, or add future write authority.
