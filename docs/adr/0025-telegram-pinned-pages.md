# ADR 0025: bounded Telegram pinned-message pages

Status: primary review accepted for isolated implementation, 2026-11-30.
Implements existing pins.list method/capability and PagedMessagesResult; no schema, SDK, App
operation or migration change. Matching App list/navigation remains separate.

Use locked Telethon1.46.0/layer233 messages.SearchRequest with empty query,
InputMessagesFilterPinned, exact resolved peer and verified optional forum topic.
At most one request of min(requested limit,100) per page and four admitted reads
per account run. No message receipt or mutation. Reuse the existing strict forum
scope check with an explicit capability argument; no monoforum topic conversion.

Continuation is an opaque canonical binary cursor binding account/chat/topic,
the original client-run random nonce and a positive exclusive offset. Keep only
one fixed-size run state, not an unbounded page registry. Reset it on every
actual account start, even if a test factory reuses its client. Recheck original
client/run and account availability after each await. The cursor is read
pagination metadata, never ownership, write, storage or resource authority.

Accept only typed Messages/MessagesSlice/ChannelMessages; reject oversized,
foreign, duplicate, unordered, nonprogressing or unavailable message rows.
Project complete actual Message DTOs. Verified explicit General scope may
supply the omitted General topic header. No inferred pin decoration write.
An ordinary full Messages vector is terminal. An empty current slice or lowest
positive ID1 is terminal; a nonempty sliced/channel response otherwise yields
the exclusive last ID, including a short/inexact response. Never use count or
short length as completion. No loop or automatic page prefetch.

Tests inspect actual locked TL serialization, scope/offset/filter, short/inexact
continuation, terminal forms, row/progress errors, General/other topics, stale
run/account/thread cursor rejection, availability and bounded cancellation.
All dependency tests and required verification stay in Actions. No real account,
session, local heavy build or existing application data is used.

Evidence: pinned SearchRequest constructor0x29ee847a and _MessagesIter source;
[search](https://core.telegram.org/method/messages.search) and
[pinned filter](https://core.telegram.org/constructor/inputMessagesFilterPinned).
Live documentation's displayed layer does not replace the locked source.


## Frozen capability correction

The schema-checked wire gate correctly rejected the initial mistaken `pins`
capability spelling. Registry174 and generated SDK both require `pins.list`.
Correct the implementation/advertisement/tests to that existing exact key;
change no frozen registry, schema or SDK and keep the rejecting wire checks.
All direct page/TL tests passed in the same gate; no paging check is weakened.
