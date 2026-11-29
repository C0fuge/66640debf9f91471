# ADR 0024: owner-bound basic text replies

Status: accepted by the primary integration owner for isolated implementation
and cloud verification, 2026-11-30. This reviews the saved November26 proposal
against the actual owner-bound History and owned text-admission implementation.
Production activation requires the matched backend/UI checks below.

## Application contract

Keep the36 operations and plugin API unchanged. HistoryPage gains required
nullable `ownerContext: {accountId, sessionId, contextToken} | null`.
Message gains required nullable `replyTo: {messageId, chatId: string | null}`.
enqueueText gains optional/null `replyTo: {messageId, rowKey, ownerContext}`.
Nested reply/context input denies unknown fields. Omitted/null preserves literal
plain-text admission. No quotes, cross-chat routing or file replies in this slice.

Use the original Page AccountStorageObservation already captured by History.
After projection under its real matching lease and a final revocation check,
register a random opaque token in an App-owned registry. Bound it to128 live
account generations; prune revoked entries, never evict a live generation or
rotate its token on paging. At capacity return null; ordinary history still
works. Retain no FDs/leases in the registry. App shutdown closes it. Tokens are
not persisted or logged. Host restart/offline state does not replace an account
generation; deletion/recreation or cancelled generation permanently invalidates
its token, including equal timestamps. Use existing random-handle primitives.

## Admission and rendering

Resolve the context before starting the existing bounded owned text job. Acquire
the actual matching original Accounts lease, then retain it through the real
metadata writer and its final lifetime check. Plain text retains its current
lease path. No network-running token, new send capability or quote_reply gate
is required for a basic reply.

Select an existing confirmed platform MessageRow within the exact destination
conversation/topic, comparing both rowKey and messageId. Reject deleted,
scheduled, local provisional, sending or failed targets. Carry the selected row
identity into TextAdmissionTarget and recheck it in the SAME transaction as
enqueue/echo. Require unchanged destination ownership, open topic and no known
posting prohibition. Construct only ReplyTarget.message_id; disallow quotes and
all other advanced send options. Caller loss retains existing owned admission
semantics; unknown completion never authorizes automatic second enqueue.

The UI stores selection with the existing client/full-thread text draft. Reply
is available only for a message in the exact current topic and an owner context
from that history response. Render a bounded plain preview and a Remove action;
preview text is never send authority. Preserve text/selection on failure or
unknown result. Clear only after a validated exact-thread sendText receipt, and
only the submitted draft revision. File sending remains independent. Display
stored safe reply IDs; local echo is requested reply metadata, not independent
server confirmation. No automatic RPC or cross-chat navigation for previews.

## Checks

Backend tests cover matching and foreign row/topic/context, same-ID/equal-time
owner replacement, revocation between preparation and commit, changed/deleted
targets, offline admission, nested unknown fields and plain-text compatibility.
UI tests cover selection/remove, thread/account switches, newer draft edits,
lost/malformed acceptance and preserving the independent file composer. Browser
coverage checks the action, preview and rendered result without real accounts.
Retain existing Telegram/MAX independent reply-confirmation tests and all
required remote regression gates. No local heavy build or real-data operation.
