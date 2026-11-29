# ADR 0027: original-owner self and sender profile cards

Status: primary review accepted for isolated next-batch implementation,
2026-11-30. Depends on the complete pinned-panel/profile-read batch gate.

Add two App reads, bringing CoreOperations from37 to39:
- getOwnProfile({accountId}) calls only frozen profile.get / capability profile.
- getSenderProfile({thread, selection}) calls only contacts.info / contacts.info.
  Selection is the existing strict {messageId,rowKey,ownerContext} shape. Its
  original Accounts observation is resolved from the existing App context store;
  the profile result itself never mints a context or future mutation authority.

Both return {accountId,profile:ProfileSummary}. Summary has required userId and
displayName; required nullable firstName/lastName/username/phone/bio/birthday,
isBlocked/isContact/isPremium, commonChatsCount (decimal string), and status
({state:string,lastSeenAt:Millis|null,until:Millis|null}|null). No avatar_path,
raw ext, access hash, local paths or input/write token is projected. Unknown
optional values remain null. Status labels may fall back for future enum values;
never invent hidden/long-ago observations or calculate a missing birth year.

Own profile captures the current original Accounts generation before other
metadata/network work; the existing async Accounts capture seam remains valid.
Sender profile uses the History generation context and resolves the exact stored
confirmed message row under that original lease. Native user ID comes only from
its stored sender_id, never a frontend name or supplied user ID. Reject missing,
deleted/scheduled/provisional or changed message identity/sender. A whole-chat
read may select its actual topic message; explicit-topic selections must match.
Recheck the target after RPC before projection. The returned sender user_id must
match the captured actual sender. The native self endpoint proves its own ID;
do not derive it from the local account ID. Anonymous/channel/group senders may
have no supported user profile: report that honestly, without a group lookup or
success-shaped fallback. Full group/channel information remains separate work.

Reuse the actual bounded owned-read job/lifetime machinery established by
ADR0026; preserve its four-job bound, original Host run/capability checks, short
metadata leases, actual Host cancellation settlement and shutdown drain. Do not
introduce a new generic framework or weaken existing pinned behavior. No lease
crosses network; no profile/cache/outbox/receipt write. Ghost allows these reads.

UI adds a capability-gated own-profile entry for the selected account and a
View user profile action for a confirmed message with a History owner context.
Cards show only observed values and account/platform context, with explicit
Refresh/Close. Bio/labels are literal escaped text; no editing, photo IO, inferred
external URL, group fallback, implicit typing/read receipt or automatic refresh.
Drafts and existing selections remain independent. Invalidate late results on
account/run/target changes; preserve phone/status privacy omissions. No numeric
IDs or token/debug fields are needed in the normal UI.

Tests pair actual native App reads with original-owner replacement, changed
sender/row, runtime/capability failure, malformed/foreign profile, stripped paths,
actual cancellation/drain and ordinary pinned regressions. UI/browser tests cover
self and sender, optional/hidden data, literal content, late account switch,
unavailable sender, drafts and desktop/mobile layouts. Heavy gates stay remote;
no real account, session, data import or system power/VPN changes.

## DTO clarification before implementation

ProfileView.profile is required and non-null; missing/unavailable profiles fail.
Only the listed observations are nullable. The actual frozen Rust Profile count
is Option<u64> (dto.rs798): commonChatsCount is canonical unsigned decimal
0..18446744073709551615 or null, without JS Number conversion. Status times are
signed i64 Millis|null. DisplayName is required observed text and may be empty;
a generic UI fallback label must not rewrite data or use the account label.

## Integrated candidate review

The paired builders and independent cross-review completed. The only UI blocker
was reading before asynchronous subscription registration; active-watch admission
now gates initial/manual reads, failed watches require close/reopen, and disposed
late subscriptions/rejections cannot authorize or change another card. Native
original-owner/run, exact sender row, required profile, privacy and real drain
checks remain in place. Final runtime/browser/Rust verification is the next
combined cloud batch, not local dependency execution.

## Native test checkpoint repair

The intermediate repeat gate passed quick/browser but stalled one of149 App tests;
148 completed. Its synchronous checkpoint had no distinct release-on-unwind owner.
Cancellation supplied the blocked test name, not the initial failing operation.
The test guard now releases the actual callback on unwind, with a real blocked
thread regression, named lifecycle deadlines and separate replacement/run cases.
The old reply stays paused through equal-birth generation comparison, and a valid replacement chat/topic/History context exists before the old reply
is released. Product guards and original-
context refusal remain. The whole combined profile/media/member batch must still
pass native/Rust checks; no success is inferred from the harness repair alone.

## Combined verification

Integrated source93b37ab/public679fdc2 passed Verify46324321750: workspace685,
private native portal/no-default/strict Clippy/fake integrations/builds and
conformance145/0/71, UI127 SDK89 fake9 MAX272 Telegram497 and eight Chromium
scenarios. Exact571 sources matched. Downloaded actual executable ELF archive,
summaries and36 compared screenshots checked; desktop/mobile new panels inspected.
This accepts this layer's scoped checkpoint, not whole-application readiness.
