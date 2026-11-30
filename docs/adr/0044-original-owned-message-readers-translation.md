# ADR 0044: original-owned message readers and translation

Accepted by primary contract/source review, 2026-11-30. Base App61 candidate
`fd0d31f`; native-only candidate44b9df8 remains subject to actual TL/SDK/lifetime
tests and independent review. Acceptance authorizes implementation of exactly the
two App read operations below. Counts remain conditional until the full exact-source
cloud/native/browser gate and artifact checks pass; the whole app is unfinished.

## Exactly two accepted App reads

```ts
listMessageReaders({thread:ThreadKey,selection:ReplySelection}) -> {
  source:ThreadKey; sourceMessageId:string;
  users:{userId:string;name:string|null;at:Millis|null}[];
};
translateMessage({thread:ThreadKey,selection:ReplySelection,toLanguage:string}) -> {
  source:ThreadKey; sourceMessageId:string; toLanguage:string;
  text:string; entities:Entity[]; fromLanguage:string|null;
};
```

All projected fields required; existing ReplySelection carries messageId/rowKey/
History ownerContext. No arbitrary message/reader/account-ID form or new proof token.
Both adapter operations sideEffect:false; App61→63 only after all required gates.
Native methods/SDK/schema stay unchanged. Validate exact echoed source/language.
Native missing/null name/date/from_language stays null; no lookup/default-language.
Reader IDs stay internal observation keys, never rendered IDs or action authority.

## Original ownership, bounds and useful honest semantics

Reuse `pinned::Service` shared FOUR actual metadata-job slots/Life, owner observation
and original run/caps/self checks (`bot_reads.rs` capture/check/call pattern), not
another independent pool. Keep one actual slot through native reply AND final owned
DB projection; signal cancellation, drain real settlement after caller loss/stop.
Capture actual chat/topic births and live confirmed message row/birth/native ID,
sentAt/direction/sender; reject local/sending/failed/deleted/scheduled/foreign-topic.
Translation additionally captures bounded local text/entities and checks unchanged
before/after native call. Never recapture a replacement owner using equal string IDs.
Native freshly attests actual peer/message/date/out/sender/topic; translation fences
its own addressed original text/entities. Final App projection rechecks original DB
source/owner/run/caps and finite read deadline; no cache writes/events/receipts.

Readers: <=4096 unique canonical positive signed64 IDs, native order, signed-Millis
dates or null (native zero date means unknown), <=1MiB safe projection, whole-fail
malformed/duplicate/oversize. Successful [] is observed empty, not full readership.
Translation: literal UTF8 text<=256KiB/entities<=1024/whole projection<=1MiB, exact
safe Entity mapping and UTF16 surrogate boundaries before rendering; no truncation.
Native empty output remains empty; unsupported rich entity/language is a read error.

## Small UI and remaining representational gaps

Confirmed History actions: capability-gated “Check readers” / “Translate message”.
No self inference from names/direction; native is final eligibility/privacy authority.
Readers show “Name unavailable” / “Read time unavailable”, no hydration/profile/chat
navigation. Simple bounded local display32 rows + explicit More for the same result;
no native pagination, total/end/read-receipt completeness claim or automatic reread.
Translation asks explicit literal lowercase ASCII two-letter target (e.g. ru/en),
no initial request, locale guessing, ru-RU coercion or detected-language claim.
Separate read-only result uses existing safe RichText/spoiler reset semantics;
no replacement/insertion into original message, cache, composer or reply draft.
Frozen translation result has no source-text echo/hash: local and native fences
cannot prove translation equals an old cached snippet. Label “Translation from the
messenger”; do not assert that exact cached text was translated. Stronger equality
would require a separately accepted frozen source echo/amendment; not in this pair.
One modal at a time, explicit Read/Refresh/Close, watch-before-read, shared persistent
client/account actual read lanes across Close/A→B→A; hard source/owner/run changes
invalidate adoption/spoilers, pending lasts until finally; no retry/autofetch.
RU/EN, keyboard/Escape/focus,375×667 and crowded text/reply/file/outbox preservation.
Gates: actual Host/source fences+lost-call drain, null/empty/malformed/UTF16 bounds,
held-close/account-switch/language-edit responses, literal rich text/privacy/errors,
no implicit RPC/receipt/cache/composer change; pair with native TL/SDK tests and CI.

## Primary implementation clarifications

Use the existing shared actual four-job metadata admission and original Life/run/
capability/self fences, with no additional independent App pool or queued requests.
A confirmed History source does not promise that native seen-by eligibility holds;
its explicit request may truthfully return unsupported/privacy/not-found. No ID
from a reader result grants later profile, navigation or mutation authority.

The exact accepted translation-language subset is lowercase ASCII two letters.
Any other tag is unsupported before dispatch, never normalized to another request.
Private read-date uses current ordinary server entitlement/privacy only, with no
purchase, subscription, privacy-setting or automatic read-receipt operation.
Native source fences remain independently enforced; the App's local content fence
is a negative replacement guard and is not a claimed native source-text echo.

Bound source and result UTF8 sizes before allocating UTF16 boundary sets. Preserve
zero native read date as unknown/null and genuine empty translation as literal
empty. Expose no raw IDs, server errors, account/chat data, paths or token details
in notices or public fixtures. Use isolated synthetic data for every check.

The two-letter target subset does not restrict an optional observed fromLanguage.
Preserve a native reported nonempty ASCII hyphen-delimited alphanumeric language
tag of at most128bytes literally (for example und or pt-BR), with no coercion or
detected-language synthesis. Missing/null is required null. Malformed or oversized
metadata fails; it is never replaced with the requested target or UI locale.
