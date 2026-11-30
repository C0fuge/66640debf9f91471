# ADR 0049: One original-owned ordinary sticker send attempt

Primary accepts the native contract below, 2026-11-30. Application journal/receipt
and UI details must be appended and accepted before those layers are implemented.
This isolated successor is not production until full paired cloud verification.

## Existing frozen method and minimal capability correction

Implement existing stickers.send -> MessageResult without new fields, client_id,
caption/path or API version. Correct only its existing four gated_params together
in Rust registry, registry.json and generated Python: reply_to.quote_text and
reply_to.quote_offset -> quote_reply; silent -> send.silent; schedule_at ->
send.schedule, each equals=None. Non-null false/0/empty string still requires its
capability; null/absent does not. Initially reject non-null quote/silent/schedule
options before native work; never silently discard them. Advertise stickers.send
only after implementation and meaningful cloud tests. Preserve other send gates.

## Native request, topology and actual result

Use exact issued ordinary Document from the original Catalog synchronously before
first await. Capture actual original Account/client/Catalog/run/caps/work/known
self; fresh actual GetMe pre/post must match captured account self. One nonwaiting
actual send lane/account ID and four global actual jobs, fixed registry60s deadline,
no network Catalog lock/queue, refresh/raw-ID healing/upload/download/filesystem.
Preserve existing no transport retries/floodsleep/autoreconnect configuration.

Resolve exact original peer. Normalize actual InputPeerSelf using actual GetMe
InputPeerUser before peer identity checks; never invent an access hash. Support DM,
basic group, observed ordinary megagroup and explicit ordinary forum topic. Fresh
exact bounded GetChannels rejects min/foreign/monoforum and validates forum topology.
Topicless forum remains explicitly unsupported until General routing is proved.
Exact live topic and optional bare reply are observed, same destination/effective
topic, ordinary non-scheduled/non-ephemeral. No linked discussion/saved subdialog.

Include broadcast channels using the fresh exact non-min GetChannels observation:
broadcast true, megagroup/forum/monoforum false, and observed creator OR strict
admin_rights.post_messages. Topic must be absent; optional bare reply must belong
to the exact channel. No guessed rights, rerouting or sender replacement.

One SendMediaRequest(peer,InputMediaDocument(exact original InputDocument),message
empty,optional InputReplyToMessage) only. Constructor-generated random signed64
correlates this attempt's UpdateMessageID; it is not local admission identity or
a promise of replay safety. No clear_draft/send_as/effect/paid flags.

Require exact correlated positive i32 native ID, at most one matching full update,
actual full outgoing tl.Message, same peer/effective topic/bare reply, original
Document ID and ordinary allowed sticker media. Missing full update/short sent
result may use at most one exact-ID readback; missing/duplicate/conflicting result
is unknown after dispatch. Broadcast requires observed out=True and post=True.
Account self and message sender remain independent: absent sender stays absent,
exact captured self PeerUser is valid; observed PeerChannel equal destination
channel/megagroup is preserved. Foreign send-as is unconfirmed/unknown, not rewritten.
Reject saved_peer_id subdialogs. Bound and validate full DTO before mapping; no fake
echo, inferred timestamp, emitted synthetic success or similar-message correlation.

Possible dispatch is marked immediately before the one native send. Trusted typed
native refusal may be definite only when no unknown marker takes precedence. All
transport/cancel/timeout/control loss and post-send/readback failure are unknown,
retry_safe:false. Shield actual owned task; lost caller signals cancellation but
retains lane until actual settlement. Stop/reconnect/auth revoke/disconnect/drain
actual tasks, including cancellation-resistant RPC and disappearing drain waiter.
No resend, fresh receipt adoption or fabricated rollback.

## Required native evidence

Actual locked TL binary codecs/InputDocument/peer/topic/bare-reply request tests;
full/short/exact readback result; DM/saved/group/forum/broadcast rights/sender cases;
wrong Document/scope/reply/self, ambiguous updates/MessageEmpty, refusal vs unknown
priority; SDK real NDJSON presence gates/parity; one send/no refresh/upload/events;
four held jobs/account busy, caller loss/stop/reconnect/deadline/cancel resistance.
No local runtime/build/tests/dependency installation or real accounts. Actions only.

## Accepted App/Core/UI amendment

Primary accepts the following exact extension. Exactly TWO App operations (candidate
69 ->71), both taking the SAME immutable identity:
`{thread,stickerId,sendContext,requestKey,replyTo:ReplySelection|null}`.
`enqueueSticker` admits at most one owned attempt; `getStickerAdmission` is strictly
read-only and never creates/adopts/dispatches a missing row. Keeping the full identity
on lookup prevents retargeting sticker/reply/intent. requestKey is1..64 ASCII
alnum/underscore/hyphen and is LOCAL admission identity only, never native client_id.

Both return exactly FIVE required fields:
`{requestKey,status,sendId,messageId,errorCode}`.
status: pending|queued|sending|sent|refused|unknown.
sendId: null or local32hex. messageId: null or exact actual native positive ID.
errorCode: null|conflict|unavailable|unsupported|invalidResult|outcomeUnknown.
pending requires an actual reserved unresolved local admission worker and all three
nullable fields null. queued/sending/sent/refused require durable sendId. Only sent
has messageId; queued/sending/sent have null errorCode. refused requires committed
positive evidence of no native dispatch and a definite non-unknown errorCode.
unknown has null messageId and outcomeUnknown; sendId only when known journal identity
exists. Missing/unreadable evidence is unknown/null, never no-send/retry permission.
No receipt is dispatch/History/navigation authority. Malformed/busy/proof refusal
before actual reservation uses ordinary App failure, without inventing pending.

`listStickerChoices({accountId,source,sendTarget?:{thread,replyTo}})` keeps old account
callers. Present target must match account exactly and capture actual cached whole
chat/topic/optional History reply, with no malformed fallback. REQUIRED nullable
sendContext is the SEVENTH outer field; inner five unchanged. Without target always
null. With target, independent128/fixed5min/no-live-eviction proof captures original
owner/run/caps/known self/source/issued ordinary document rows/exact target/reply.
Actual stickers.send is required. Favorite/preview tokens never authorize send.
Source/list freshness and favorite revocation fence new admission/dispatch; consumed
proofs permit exact identity lookup only, not second keys or fresh receipt healing.

Under one bounded App mutex, find existing exact pending/consumed identity FIRST,
then reserve shared actual FOUR metadata jobs and nonwaiting same-account sticker
lane, then consume/reserve before any await. Busy preserves proof. Exact duplicates
return the original receipt only; any changed intent with same key conflicts.
Hash full canonical intent including literal opaque stickerId, full thread, original
context hash and exact nullable reply. Journal lookup precedes fresh proof/TTL/run
checks for descriptive recovery; original revocation still prevents stale adoption.
Expired/consumed/cold query never mints a new observation, run or dispatch grant.

Bound in-memory receipt ownership by account incarnation, not completed request
count. At most128 lease-free account fences and the actual at-most-four pending
attempts remain; terminal per-request identity stays in the durable journal. Opaque
send contexts include independent service, owner-incarnation and proof randomness.
Same-service lookup requires its original non-revoked owner stamp before/after the
actual callback. A genuine fresh target read may rotate a revoked account fence,
but the older same-service literal stays unknown, including equal SQL birth.
A foreign-service literal permits only exact hashed cold descriptive lookup and
never a new proof, frame or dispatch grant; changing its prefix breaks that hash.
Real committed account removal may reclaim an already-revoked fence, without
clearing a newly observed live incarnation on a delayed event. No filesystem lease
or permission is reconstructed from the stamp. Failed removal does not require an
application restart before a genuinely new owned read can issue a new proof.

Schema14 adds one bounded STRICT sticker_send journal with account FK cascade,
unique(account_id,request_key), immutable32hex ID,32byte proof+intent hashes,
plugin/account birth and bounded canonical destination rowid/birth/kind/topic/reply
identity, queued|sending|sent|refused|unknown phase, nullable actual message ID/static
error code and timestamps. SQL constraints enforce phase/null/immutable identity.
No raw document/access_hash/file_reference/path/run token persisted. Each row<=8KiB;
indexed point reads. Retain key/intent/terminal receipts until account removal; no
TTL/outbox deletion/eviction can enable reuse. Recreated owner cannot revive old proof.

Use genuine Core managed_proofs().with_transaction configured WAL/FULL and existing
ingest scheduling mutex, owned bounded callback and original binding/predicates
before effects and immediately before commit; no NORMAL/local_tx nesting fallback.
This is scheduling/durability reuse, not a filesystem/source proof. Commit queued
then mint exactly one in-memory original live grant. Existing/cold rows never grant.
FULL queued->sending CAS commits before Host invocation; uncertain commit never calls.
Private one-use StickerFramePermit rechecks original actual owner/binding, exact
SQL destination/reply, stop/run/caps/self/TTL synchronously immediately before the
actual Supervisor conn.send_frame queue operation, with no intervening await.
No generic file InputScope, refreshed grant or generic retry path.

No offline scheduler, Outbox row/kind/retry/reconcile, provisional History echo,
file/source stage or ordering promise relative to text/files. Cold FULL recovery
before fresh admission marks queued refused/unavailable and sending unknown; failure
disables this feature. Neither startup nor lookup dispatches. Same actual owned task
continues after publishing known queued receipt, retaining shared Life/Directory
through actual native settlement and final writer. Lost caller/query never releases
slots/cancels earned work early; shutdown cancels and drains actual settlement.

Confirmed full native result validates exact positive ID/target/topic/bare reply and
ordinary sticker. Preserve observed sender independently of account self per native
contract; NEVER require sender==self for channel/anonymous sends. Native owns exact
Document/random_id correlation. One narrow transaction-scoped owned ingest helper
adopts normal native-ID Message and settles receipt atomically with original owner/
destination/reply pre/post fences. Do not call public apply_sent (nested local_tx,
stub), invent a conversation, clear drafts, overwrite unrelated rows or infer unknown
from similar events. Exact earlier native-ID event converges idempotently. Publish
sent only after known commit; possible send plus failed settlement stays unknown.

UI: composer-scoped entry captures immutable platform/account/full thread/topic/reply
and observed destination label. Account tools has no Send and omits sendTarget.
Explicit Send confirmation names destination/row; changes close/invalidate it without
rerouting. Preserve text/reply/file/caption/jobs/outbox. Actual per-client admission
ledger survives panel Close/A->B->A; status is visible and explicit Check status uses
the same exact immutable identity. No automatic retry/new key/fresh proof after lost
reply, no resend button for unknown. No automatic send or draft consumption. RU/EN375,
keyboard/focus and long literal destination labels are required.

## Paired cloud evidence

Real FULL commit/rollback/lost-waiter/pending/missing lookup; concurrent same key one
frame and changed identity conflict; busy before proof consumption; expired consumed
lookup; cold queued no dispatch/sending unknown; actual held frame queue followed by
owner/chat/topic/reply/run/caps/self/TTL change; actual four jobs/lost caller/stopdrain;
no echo/genericretry; exact result+early native-ID merge and storage failure unknown;
schema13->14 rollback/null/immutable identity; strict seven-field/null independence;
real Chromium destination/cancel/late result/account switch/recovery/draft preservation.
All prior native, UI, History/media and full workspace gates remain mandatory.
