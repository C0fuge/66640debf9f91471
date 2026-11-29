# ADR 0029: observed group member list

Status: primary review accepted for isolated implementation, 2026-11-30.
Depends on complete shared-media discovery verification; both reviewed layers
may share one combined gate and promotion, never bypassing that dependency.
No plugin API/schema
amendment, migration, member search or member mutation is introduced.

Add exactly one App read (CoreOperations41):
`listChatMembers({thread,filter,limit,cursor})`. Thread must have topicId:null and
refer to an existing group/channel, never a DM or fabricated one-person group.
Filter is exactly all/admins/banned/restricted/bots; limit1..100; cursor is required
nullable nonempty opaque text up to4096 bytes. The App sends query:null and only
frozen members.list under exact members capability. It never accepts member IDs,
query, paths or rights from the UI. A topic view may explicitly request its parent
whole-chat thread; the list remains group-scoped, not topic membership.

Return `{thread,filter,items:MemberPreview[],nextCursor:string|null,total:string|null}`.
Total is the native optional filtered u64 count as canonical decimal, never a
locally guessed global count or an exhaustion oracle. Each preview has required
userId, required known role(owner/admin/member/restricted/banned/left), plus required
nullable displayName, firstName, lastName, username, isBot, isContact, rank and
joinedAt(signed i64 decimal milliseconds). Preserve null and observed empty text.
Strip phone, avatar paths, raw ext/admin rights, inviter IDs and all unrelated
private data. Missing/foreign/duplicate/local user IDs, unknown roles, wrong
scope and malformed pages fail instead of becoming empty success. A native deleted
user may legitimately carry only an ID and role: the UI shows Name unavailable.

Reuse the existing actual four-job owned read pool shared by pinned/profile/media
reads. Original Accounts capture precedes other metadata/network; exact whole-chat
identity/kind and original Host run/capability Arc are checked before RPC and again
under the original short binding during projection. No lease crosses network.
Caller loss, cancellation and shutdown retain the actual Host waiter/permit/
directory until settlement and drain actual metadata. No cache/contact/member/
reference/outbox write, receipt, typing or future mutation authority. Ghost allows
these reads. Remote membership does not imply rights to manage a member.

The group header's capability-gated Members panel has explicit filter/Refresh/
Load more/Close. Register the real account/reset/inventory watch before reads;
failed/delayed watches admit none. Changing filter, account/run/group or closing
invalidates late responses and clears old continuation, retaining the real pending
call slot until settlement. Use32-row pages/eight pages/256 visible members;
short/empty pages carrying a fresh cursor may continue. Reject repeated cursors
and duplicate member IDs across pages, report local cap separately from native
end, and distinguish unavailable/error from successfully empty. Native total is
labeled as reported for this filter. No search field, profile/native-ID navigation,
block/ban/admin/invite controls, photos or derived external links. Names/rank/
username are literal text; only observed flags appear. Compose a display label
from observed names in UI without rewriting the projected observations. Drafts,
reply and selected file remain independent; mobile/keyboard dialog controls fit.

Tests pair actual native App reads with exact query:null/filter/scope params,
safe projection/null/precision, permissions and native refusal, malformed results,
original run/destination replacement and shared service regressions. UI unit and
Chromium checks cover filters, pagination/total/empty/error/cap, delayed/rejected
watch, late filter/account/run responses, literal content, drafts and desktop/
mobile. Existing frozen Telegram members.list is implemented in a separate native
agent branch, with no members.search capability and no silent filtering of banned
non-user peers. Required dependency/Rust/browser verification stays in Actions;
no real account/session/data or local heavy/system power/VPN changes.

## Combined verification

Integrated source93b37ab/public679fdc2 passed Verify46324321750: workspace685,
private native portal/no-default/strict Clippy/fake integrations/builds and
conformance145/0/71, UI127 SDK89 fake9 MAX272 Telegram497 and eight Chromium
scenarios. Exact571 sources matched. Downloaded actual executable ELF archive,
summaries and36 compared screenshots checked; desktop/mobile new panels inspected.
This accepts this layer's scoped checkpoint, not whole-application readiness.
