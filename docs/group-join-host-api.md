# ADR0070 Host/Core handoff

This source foundation provides original-account transport and local adoption.
It does not add App receipts, UI, Native join authority or verified support.
The ownership and evidence types are opaque, nonserializable and have private
constructors. Protocol DTOs remain pure serializable syntax.
Creation and joining use distinct authority and row types.

The public Rust entry points are:

```rust
HostHandle::capture_group_join_origin(AccountStorageObservation) -> JoinOrigin
HostHandle::preview_group_join(&JoinOrigin, GroupPreviewJoinByLinkParams,
    CancellationToken, JoinWorkOwner, Instant) -> JoinReview
HostHandle::join_original_group(JoinReview, CancellationToken,
    JoinWorkOwner, Instant) -> JoinOutcome
HostHandle::read_joined_group(JoinAck, CancellationToken,
    JoinWorkOwner /* exact whole-thread guard */) -> JoinedGroupObservation
Core::group_join_target_is_absent(&JoinReview) -> bool
Core::ingest_joined_group(JoinedGroupObservation,
    Arc<dyn Fn() -> bool + Send + Sync>) -> JoinedGroupRow
Core::joined_group_row_is_current(&JoinedGroupRow) -> bool
```

These are asynchronous fallible APIs; the listing elides `Result`/future wrappers.
`JoinWorkOwner` is the consumer's genuine `Arc<dyn Send + Sync>` holding its
existing settings4 job, original account lane and storage work. A marker or new
replacement guard cannot certify actual consumer work. Host retains the same
owner through queued publication, write/flush, live or late Native response and
targeted read. The owned Core writer retains it, the exact whole-thread guard
and the original storage binding until that worker settles. Caller cancellation,
timeout or lost EOF waiter cannot settle already published work. Owned process
exit releases Host work only after the actual owned reader and writer close.

Capture the original enabled account/storage/run before review. Fix the App
preview deadline at its original admission, before awaits; pass that deadline
into preview. `JoinReview::preview()` exposes the strict six-field native matrix,
`origin()` the captured metadata and `expires_at()` the original bounded deadline.
The review itself has no job, binding lease or FD. It keeps the literal secret
input privately for one consumption and must never be logged or persisted.
Already/unavailable reviews cannot admit final work. Use the optional Core
absence read to project known row collisions as unavailable before final work;
the later transaction independently requires row absence.

App reserves the safe receipt and opaque Open token before passing the consumed
review to final. It passes the minimum of the original review expiry and final
admission plus 60 seconds. `JoinOutcome::Acknowledged(JoinAck)` is strict original
Native success, with no persisted row yet. `JoinOutcome::Refused` contains private
settled evidence only for the original live final response and closed native
detail. Project its safe basis into the receipt and drop the evidence. Ordinary
errors, malformed frames, timeout, cancellation, process exit and late responses
provide no positive refusal or retry permission. Once App declares unknown,
late evidence can only drain; it cannot upgrade that receipt.

After an ACK, retain the original account lane and acquire that exact chat's real
whole-thread coordination, in that order. `read_joined_group` performs one
ordinary targeted `chats.get` on the same origin and remaining deadline. It
requires the reviewed canonical marked channel ID/title/about, ordinary
Conversation `kind="group"`, explicit false forum/scam/restriction observations
and `ext.telegram.group_metadata.kind="supergroup"` with boolean edit flags.
It discards the entire extension before returning the sealed observation.
The conditional writer inserts only an absent row under original birth/plugin/
self/storage checks, ordinary merge/path handling and the normal local change
bus (`service="group_join"`, `event="local.group_joined"`). Independent event
insertion is a collision, including an otherwise equal conversation.

Keep only the resulting `JoinedGroupRow` in the acknowledged safe receipt.
It retains the original origin plus actual inserted row ID, birth and kind,
with no work/FD/storage lease or secret. Every Open, including the first, holds
original account lane then the exact whole-thread guard, performs ordinary
navigation preparation, and checks `joined_group_row_is_current` immediately
before selection while those guards remain held. Do not select after another
unchecked await. The check is a pure local observation: it performs no Native
read, mutation, message, receipt, repair or unknown upgrade. Row replacement,
account/storage/run loss or receipt eviction refuses Open locally. Keep a joined
acknowledgement if only navigation preparation fails.

No local runtime/compiler acceptance is claimed. The isolated raw-wire fixture
and Rust regression sources are intended for the coherent cloud verification
batch after the Host/Native boundary review and App integration.
