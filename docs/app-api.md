# UI to core API

The TypeScript declarations in `app/ui/src/core/index.ts` define the Phase 3 wire types and pane interface. A pane receives a `CoreClient`. The native application owns one Rust runtime, History and Outbox for its database. Every send has exactly one account and chat destination.

## Transport

The Tauri adapter invokes `core_request` with one argument named `request`, containing a `CoreRequest`. The Rust dispatcher allowlists the methods in `CoreOperations`. Return the matching `CoreReply`. For example, `{"request":{"method":"inventory","params":{}}}` returns `{"ok":true,"value":{"plugins":[],"accounts":[],"mediaAccess":{"saveCopy":false},"composerAccess":{"chooseFile":false}}}` on an empty browser installation. Client methods resolve to the value or reject with a `CoreFailure`. Adapter transport failures reject with `unavailable`. Never automatically replay a mutation after a lost reply.

`subscribe` installs a listener on `core-change` and resolves once it is active. Its return value removes that listener idempotently. The future loopback, token-authenticated development server uses the same requests, replies and invalidations, with transport-level request correlation. Plugin RPC, SQL, native paths, arbitrary invoke names and secret-store operations are private to Rust.

The development server accepts WebSocket upgrades only at `ws://127.0.0.1:43127/core` from the exact Origin `http://127.0.0.1:5173`, with subprotocol `ch-core-v1`. Its first text frame must be `{"token":"…"}`. Upon success the server subscribes to changes and sends `{"ready":true}`. Subsequent frames carry `{"id":"…","request":CoreRequest}`, corresponding `{"id":"…","reply":CoreReply}`, or unsolicited `{"change":CoreChange}`. Allow up to 16 concurrent requests per connection, using unique string IDs up to 128 bytes. The server caps inbound messages at 256 KiB and closes malformed or unauthenticated connections. The token is a fresh 256-bit capability from a private file for that process. Supply it to the browser via a URL fragment. Keep it out of URLs sent to the server, logs and persistent storage.

DTO member names use camelCase. Required nullable members are present with JSON null. Optional members can be omitted. All IDs and cursors are opaque strings. An account ID identifies its plugin through inventory. A thread is the tuple (accountId, chatId, topicId). A null topic selects the whole chat for reads and the main chat for sends. Never combine messages from two accounts or chats through person identity.

`Millis` is a signed base-10 integer string of Unix milliseconds, including negative times and zero. Convert protocol timestamp values at the Rust boundary. The UI can convert a valid JavaScript Date range for display and fall back when out of range. Counts and range offsets are nonnegative safe JSON integers. Clamp display counters above the safe range. Reject invalid numeric request parameters.

## Reads and invalidation

- `inventory` combines discovered plugin snapshots and persisted accounts in account display order. For a removed plugin with remaining accounts, return an unavailable summary using its persisted name if available, otherwise its ID. Capabilities come from the current handshake. Null means no live handshake. A capability value of true or an object enables its key. Basic text send is a required method. Present runtime account state from the host, falling back to stopped/disconnected with reconnecting false when absent. Treat unknown platform status values as displayable text. Project manifest auth methods and settings schema for use in generic forms.
- `listChats` projects `ch_db::list_conversations` through a Rust-owned read connection. Preserve its ordering and archive filter. Each row has a whole-chat key and core-derived preview, dates and unread state. Display title fallback is the chat ID. Unknown post permission is null.
- `history` maps latest, refresh, older and newer to the corresponding History operations (latest uses `open`). Latest uses cached data. Refresh explicitly requests a platform update. A limit of zero selects the service default, otherwise cap at 200. Return the service's oldest-first order, including its gap markers. The before/after cursor is the corresponding boundary message’s **messageId**, exclusive and scoped to the requested thread. Older with null starts at the latest edge and may fetch. An empty cached page can have moreOlder. A stale or foreign anchor produces a typed error. Re-open the thread after a stale cursor.
- Within a thread use **rowKey** for a rendered row, also for matching the outbox echo. It is the string form of the local message row ID. **messageId** identifies the current platform message or provisional local echo. Echo adoption can replace the provisional ID or coalesce rows. Replace the old page on reload. A gap ID is scoped to the exact thread. `fillGap` returns whether it closed. Re-read the visible window after each requested fill, even when no message changed.
- `search` delegates to local Search using chat/topic scope, newest order and the supplied UTC offset in minutes east of UTC. Use the returned nextOffset with the same query, scope and offset from UTC. Search replies are individual SQLite snapshots. Concurrent edits may shift subsequent pages. Each snippet's highlights are relative to that snippet. Message entities refer to message text. Both use half-open UTF-16 code-unit ranges (in `A😀B`, the emoji has offset 1 and length 2). Render text as text, ignore unsupported entity types and malformed spans. Message direction controls delivery details and bubble styling. Both directions remain left-aligned. Theme accent affects accent elements only.
- `CoreChange` is an invalidation. Subscribe before initial reads. Inventory events invalidate inventory. Account events invalidate that account's inventory row, auth, settings, chats, visible history, search and outbox. Reset invalidates every active snapshot. The bridge watches both the core bus and outbox subscription. Unknown scope or receiver lag on either stream produces reset. A reconnect also emits reset after the new listener is installed. Group redundant invalidations, discard stale responses when the selection changes, and re-read once more if a change arrived during a read. A notification causes a cached latest read, never an automatic platform refresh. Other visible history windows may be discarded and reopened at latest on reset. Separate calls have no shared transaction.

A `chatActivity` event can include `actorName` for an incoming action from a
current Telegram group member whose name is saved on the same account. Cancel
events and unconfirmed names use the existing generic action. The renderer uses
the name only in Telegram group chat rows and hides it in streamer mode.
- Run synchronous DB, outbox and search work off UI threads. Chat rows, search hits and outbox items come from the core. The UI never generates demo records or speculative echo rows.
- `enqueueText` is a mutation on both transports. A lost reply, malformed acceptance or worker failure can leave local admission unknown. Preserve the draft until a valid sendText receipt for the exact thread is received; honor explicit outcomeUnknown regardless of error code. Cached outbox/history reads never prove that a missing admission did not occur, and never authorize an automatic second enqueue.

## Whole-chat preferences

`listChats` exposes required nullable `pinned` and `markedUnread` values. Null means the core has no stored observation. The unread count remains independent of the manual mark.

Chat-list rows may include `lastMessageThumbnail` with `messageId`, `rowKey`,
`revision` and `kind`. The field describes an exact latest cached photo, video,
GIF, video note or sticker without a spoiler. The same projection is available
in the inbox, archive, category results and folder results.

`openChatThumbnail({thread,thumbnail})` takes the whole-chat thread and its
original projected thumbnail. It returns an image descriptor for
`cachedMediaSource`, or null for a thumbnail that is absent or has changed.
Only account-owned cached static image files are eligible, including a cached
full photo when its thumbnail is unavailable. The operation reads the cache
without contacting the messenger. The renderer closes the descriptor after
loading the image and hides thumbnails in streamer mode.

- ADR0010 adds exactly two operations, bringing `CoreOperations` to 36. `refreshChatFlags({thread})` requests one exact whole chat from the current account run. It requires `chat.get`. A successful result contains `{thread, sessionId, contextToken, pinned, markedUnread, archived}` after ADR0011. The three flags are nullable observations from that response. Missing fields preserve stored values and return null. A null token means no field was observed.
- `setChatFlag({thread, sessionId, contextToken, flag, value})` accepts `pinned`, `markedUnread` or `archived` and a boolean. The context authorizes only freshly observed fields on the same row and run. The setter requires `chat.flags` and the matching `chat.pin`, `chat.mark_unread` or `chat.archive` capability. An acknowledged result resolves to null. A committed plugin event or explicit targeted refresh supplies display evidence.
- A review supersedes the previous proof for the same thread. Proofs expire after 60 seconds and authorize a single attempt. At most 64 proofs and four concurrent operations are admitted. Request a new review explicitly after reconnect, a new panel, or an ambiguous write. A lost acknowledgement can leave the platform outcome unknown. Never retry the write automatically.
- ADR0011 extends that same result with required nullable `archived`, and the same setter accepts `flag: "archived"` under `chat.archive`. An omitted plugin observation remains null and grants no archive authority. Only a committed observation/event moves a row between Inbox and Archive; an Empty setter reply does not. The operation count remains 36.

## Attachment metadata view

ADR 0005 adds optional `Message.attachment: Attachment | null` alongside the existing
`mediaKind` fallback. The eight fields are `kind`, nullable `name`, `mime`, `bytes`,
`width`, `height`, `durationSeconds`, and `hasSpoiler`. Byte counts are exact unsigned
decimal strings; numeric dimensions/duration above JavaScript's safe integer range
become null. Unknown and absent values stay unknown rather than receiving guesses.
Only confirmed stored media receives the projection; deleted messages, `local:` IDs
and unconfirmed sending/failed echoes receive null. No paths, URLs, cache flags,
platform extensions or upload source locations are projected.

The thread renders metadata as escaped text with the existing caption. Spoilers
withhold metadata from the DOM until a local reveal for the exact account, chat,
topic, row, message ID and attachment metadata. A changed attachment requires a new
reveal; switching conversations can reset reveals. Deleted/provisional messages
never reveal metadata, and old `mediaKind`-only messages keep a generic summary.
The metadata projection itself adds no operations or network fetches. Its separate
attachment-job controls are defined below; no upload controls are added.

## Attachment jobs

ADR 0007 adds four short operations, bringing `CoreOperations` to 27:

- `startMediaDownload({ thread, messageId, sessionId, requestKey })` reserves an explicit full-attachment download.
- `startMediaSave({ thread, messageId, sessionId, requestKey })` reserves an explicit native Save-copy from the account cache. It never downloads implicitly.
- `listMediaJobs({ thread, cursor, requestKey })` reads at most 16 receipts, newest creation first. Both nullable parameters are required; at most one can be non-null. Exact-key recovery returns zero or one job and no continuation.
- `cancelMediaJob({ thread, sessionId, jobId })` requests cancellation promptly and returns the actual receipt. Completion can win a late cancellation.

`Inventory.mediaAccess: { saveCopy: boolean }` is required. False means no reviewed
native Save provider; browser production uses false. It says nothing about whether
a particular attachment remains cached. No renderer path, URL, bytes, native command
or file handle is accepted or returned. Save has no open/reveal/upload counterpart.

`MediaStart` carries the exact stored message topic, including from whole-chat
history, plus a session ID learned through listing and one fresh ASCII random
request key for that explicit intent. A null-topic jobs list means exact null-topic
receipts, not a union of topic jobs. List and cancel do not require the old message
or chat row to remain present; account ownership still applies. UI recovery must
retain observed exact topic scopes when switching views or deleting a message.

Each `MediaJob` exposes only `id`, `sessionId`, `requestKey`, `thread`, `messageId`,
`kind` (`download` or `save`), `state`, `cancelRequested`, nullable unsigned decimal
`doneBytes`/`totalBytes`, and nullable `error`. State is one of `queued`, `running`,
`choosing`, `committing`, `cancelling`, `succeeded`, `failed`, `cancelled`, `unknown`.
`MediaJobError` has a normal `CoreFailure.code`, boolean `outcomeUnknown` and a safe
reason enum: `notCached`, `unsafeCache`, `changed`, `tooLarge`, `destinationExists`,
`unsupportedDestination`, `unavailable`, `internal`. It contains no raw error text.
`MediaJobPage` carries `sessionId`, `jobs`, nullable `nextCursor` and
`remainingRequestKeys` (0–4096). This quota counts accepted keys, not running slots.

The core retains accepted keys and exact receipts for its entire session, up to
4096, without eviction or replay. Starts and cancel are side effects in both
transports; lost or malformed replies are outcome-unknown, while list is a read.
A lost start retains its original key/session and is recovered only through a
same-key list, never an automatic restart or a fresh key. A zero-result lookup may
race admission and is still unresolved. A process-session change cannot prove
that an earlier Save did not publish a copy. A new copy requires explicit review
and another user intent. Existing files are never replaced in this batch.

The UI subscribes before reading one bounded jobs page and rereads on the captured
account's invalidations/reset. Earlier-page navigation remains an explicit local
read and never changes history cursors or gaps. Starts occur only from explicit
Download/Save-copy clicks after learning the session; mounting, reconnecting,
revealing a spoiler or listing jobs never starts a transfer. Pending intent keys
survive panel closure/account switches in a bounded per-client memory store.
Returned late results cannot update an unmounted or different-account panel.
Unknown cancellation requires a fresh receipt read before another cancellation.
The attachment's exact-topic actions stay behind its local spoiler reveal, while
header jobs access remains available for recovery after deletion. A changed
visible attachment blocks new starts until its actions are reopened. Native Save
can use an enabled account's safe cache while the plugin is stopped; a false
provider hides Save. No cached-existence flag or future cache guarantee is shown.

## Ordinary reaction interactions

ADR0008 adds exactly three operations, bringing `CoreOperations` to 30:

- `refreshMessageReactions({ thread, messageId })` explicitly reads that exact
  stored target and its account/chat policy, returning a `ReactionContext`.
- `setMessageReactions({ thread, messageId, sessionId, contextToken, keys })`
  replaces the complete ordinary key membership, including `[]` to clear.
- `listMessageReactors({ thread, messageId, sessionId, contextToken, key, cursor })`
  explicitly reads one bounded page; both nullable filter/cursor fields are required.

`OrdinaryReactionKey` is exactly `{ kind: "emoji", emoji }` or `{ kind: "custom", id }`.
Literal sequences and opaque IDs retain exact identity; paid input and chosen-order
claims are outside this slice. `ReactionItem` contains `key`, nullable unsigned
decimal `count`, and nullable `mine`; `ReactionSnapshot` contains `items`. Optional
`Message.reactions` is read-only cached metadata: absent/zero stored rows are unknown,
negative stored counts become null, and cached personal choice stays null. It is
never a write proof or permission to infer a chip-toggle from missing state.

`ReactionContext` carries its own reaction-service `sessionId`, nullable
`contextToken`/`expiresAt`, nullable `snapshot`/`availability`, and `canSet`.
`ReactionAvailability` contains nullable `keys`, `allowCustom`, and nullable decimal
`maxPerMessage`. A null catalog permits literal ordinary emoji; a finite catalog
remains authoritative even if `allowCustom` is true. Listed custom keys are allowed
with the live custom capability even when `allowCustom` is false; arbitrary custom
ID entry and assets are deferred. The frozen handshake default for `reactions.set: true` or `{}` is a known plugin bound of 1; a valid explicit integer `max >= 1` is respected. A malformed explicit maximum, including null, disables writes rather than becoming a default or an unbounded allowance. Runtime unknown `maxPerMessage` never becomes 0, 1 or unlimited.

Refresh is explicit, never a mount, invalidation or checkbox effect. Only the newest
matching local generation can install a proof. A token expires after 60 seconds,
belongs to the exact account/chat/message topic, and is unrelated to media-job
sessions. A write consumes the proof before dispatch, invalidating reactor cursors;
every subsequent write requires another explicit refresh. The result is
`{ snapshot: ReactionSnapshot | null }`: a missing reported snapshot stays unknown,
while an explicit empty array is known-empty. Lost/malformed writes use
`outcomeUnknown`; both transports classify replacement as a write and the other two
operations as reads. Neither automatically replays work.

Each reactor page contains `items` and nullable `nextCursor`. A `ReactorItem` exposes
only `userId`, ordinary `key`, nullable escaped `name`, and nullable `at: Millis`.
Backend pages use 32 rows, at most 8 RPC attempts/256 rows per context and 128 global
cursor/page receipts. Changing a filter does not reset its context budget. A short
or empty page with a continuation remains pageable; absence alone ends traversal.
No paged data is written into `Message.reactors`, and no exhaustive stable-list
claim, asset URL, avatar or unread/paid control is added.

The thread shows at most eight cached ordinary chips, labels them a partial view,
and offers explicit View/refresh. Opening the panel, selecting checkboxes/changing
the reactor filter, history invalidation and reconnect send no reaction RPC. Initial
choices are unselected; cached mine/count never grants a proof. Finite catalogs use
checkboxes and unrestricted ordinary catalogs use bounded literal emoji input;
there is no custom-ID text input. Confirmations list the entire new ordinary set
and every current choice that will be removed, including custom keys. No-op clears
and order-only proposals are disabled. Local ceiling16 and all known plugin/runtime
limits are enforced independently; empty/limit0 policy still permits an explicit
clear of a known nonempty selection. Read-only custom reactor filters may use
reported keys without the separate custom WRITE capability.

Panel proofs/generations never survive unmount/account switch. The UI evaluates
expiry using current `Date.now` on rendering/actions and repaints expiry locally;
it never refreshes automatically. A consumed/lost write remains blocked until a
new explicit refresh. Each context retains at most eight local page receipts;
filter changes do not restore its request/row budget, cached pages can be reviewed
without another RPC, and a reached local limit preserves the continuation rather
than presenting a false end. Late pages or refresh replies cannot replace a newer
filter, account, target or expired context.

## Sends

`enqueueText` validates a nonblank body and thread ownership, checks known posting restrictions and delegates to `Outbox::enqueue(SendText)`. Preserve the original text. An empty entity list is omitted when constructing the plugin request. Formatted sends require `send.entities`. Keep the original draft until acceptance. An ambiguous transport error requires reloading outbox and history before another user-initiated send.

`listOutbox` includes text and file sends. Whole-chat reads include topics, selected-topic reads are exact. Each receipt includes its actual thread, opaque client ID, `kind` (`sendText` or `sendFile`), nullable decimal `doneBytes`/`totalBytes`, and nullable echoRowKey. File transfer counters require a matching core upload observation. Cancel a queued/sending item using its exact receipt thread; delivery can win the race. Only failed text items support manual retry. A text row with an unknown delivery outcome requires explicit confirmation before retry. File delivery uncertainty stays visible through the existing outcomeUnknown projection.

## Single-file composer

The four operations and exact shapes are in [ADR0009](adr/0009-single-file-composer-ingress.md). Subscribe to account invalidations and read `listFileStages({thread, cursor:null, requestKey:null})` for the current file-ingress session. Other subsystems' tokens cannot authorize these operations.

- `startFileSelection({thread,sessionId,requestKey})` captures one explicit user choice. A same-key replay returns its existing process receipt. Linux desktop uses the native portal, sharing one reservation with Save. The browser demo has no provider unless its isolated devserver starts with `--file-fixture`.
- `listFileStages` reads up to 16 receipts for the exact thread. Supply either a current-process request key or a continuation token. Recovered durable stages have a null requestKey and the new session ID.
- `enqueueFile({thread,sessionId,stageId,caption,asFile,spoiler,silent?,scheduleAt?})` starts verification and returns a FileStage. The literal caption is limited to 1024 Unicode scalars and 4096 UTF-8 bytes. Rust rechecks live permissions and options, verifies the immutable staged bytes, and durably claims this stage before its single initial outbox admission.
- `cancelFileSelection({thread,sessionId,stageId})` requests local cancellation or explicit ready-file discard. Once admission has started, use `cancelOutbox` on an eligible retained delivery receipt. Failure to prove a ready file unreferenced retains its bytes.

`Inventory.composerAccess.chooseFile` indicates native provider setup. Selection/copy, local admission and network transfer have independent states. UI receives bounded metadata and opaque identifiers. Recover a lost start through its key, then read its stage; a lost enqueue never warrants a new file send. A consumed stage with a missing outbox row still proves local admission. A recovered claim with a missing row stays admissionUnknown. Neither permits resubmission. All file mutations can return transport outcomeUnknown; list is a read.

The optional `scheduleAt` is a canonical whole-second Unix millisecond string
for one prepared Telegram photo, video or document at least 60 seconds ahead.
The desktop exposes it only with `composerAccess.scheduleFile` and the original
stable plugin API 1.19 or later. Schedule and silent send are separate choices.
A verified scheduled ID produces an Outbox receipt with its original
`scheduleAt` and a null History echo. Confirmed sources can be retired after
the original full settlement and source closure. Exact-thread Outbox reads
include their bounded recent receipts after retirement. Unknown outcomes
retain the source without redispatch.

Retained bytes are limited to 2 GiB/file, 4 GiB/account, 8 GiB total and 16 byte stages. The service keeps consumed and uncertain files. Reaching a byte or stage ceiling can prevent future selections until reference-safe reclamation is implemented. A process accepts 4096 selection keys, at most four owned jobs and one active copy/hash scan. Explicit discard and reads remain available at the key limit.

## Message actions

ADR 0003 adds exactly four typed calls to the bundled `ch-core-v1` application API:

- `editText({ thread, messageId, text, entities })` replaces confirmed outgoing text. `entities` is required, uses UTF-16 spans, and `[]` explicitly clears formatting. Both `edit` and `send.entities` must be live, including for an empty entity list. Media captions, service messages, scheduled messages and incoming messages cannot be edited in this batch.
- `deleteMessages({ thread, messageIds, revoke })` accepts 1–100 distinct confirmed IDs in the exact thread. `revoke` is explicit: true requests everyone, false requests only the current user and requires `delete.for_me` in addition to `delete`. After confirmation the existing local user-deletion effect hard-deletes rows; remote deletions retain the existing tombstone policy.
- `pinMessage({ thread, messageId, silent })` pins one stored message and requires `pin`. Both boolean values of `silent` are carried explicitly. Personal-only pins are not exposed.
- `unpinMessage({ thread, messageId })` unpins one stored message and requires `unpin`. Unpin-all is not exposed.

Each call resolves to null only after its local effect commits. The bridge resolves the persisted account owner, verifies exact account/chat/topic ownership and rejects provisional `local:` IDs and unconfirmed outbox echoes before RPC. A whole-chat history can display topic messages, but mutations must target the displayed message's exact topic. Closed-topic posting restrictions do not prohibit these actions. The backend checks the current method and parameter capabilities, independently of UI visibility. The UI offers keyboard-accessible controls, confirmation dialogs, explicit deletion scope and disabled controls for provisional messages. Editing has its own dialog and never changes composer drafts.

The frozen edit response requires `MessageResult.message`; its ID, chat and topic must exactly match the requested target. Missing or foreign confirmation fails without invented local content. Confirmed responses use `Ingest::apply_edited`, `apply_deleted` and `apply_pinned`, publishing normal account invalidations. Event echoes before or after the reply converge through the same ingest rules. Application `Message.isPinned?: boolean` projects the stored pin state.

Application `CoreFailure.outcomeUnknown?: boolean` marks a mutation that may have executed, including malformed/mismatched confirmations and failed local persistence after platform success. The bridge invalidates the affected account. Both transports preserve this flag while replacing raw plugin messages with safe text; a lost transport reply is also unknown for these four actions. They never automatically replay a mutation. The UI blocks another action until a successful history reload, then requires another explicit user action after reviewing the result. A definite rejection leaves the database unchanged.

UI and backend must come from the same bundled version. Runtime method presence and current plugin handshake capabilities gate the controls; backend validation remains authoritative. This application amendment does not alter plugin API 1.0.0, schemas, SDKs or database migrations. Read receipts and synchronized drafts remain deferred.

## Accounts and sign-in

`addAccount` delegates to Accounts with a generated ID and starts the account. The integration fixture may provision an isolated fake account with the fake plugin's connected start setting. The generic add path uses the selected manifest and supplied settings. Use Accounts' settings projection. The response exposes nonsecret values and names of configured secret fields. On save, values replace ordinary stored settings. For a secret field, omission keeps it, null clears it, and a string replaces it.

The Rust bridge owns a transient current sign-in step per account. Subscribe to applied auth changes before starting accounts (CoreConfig supports deferred autostart). Set or replace the step on auth.step, clear it on completion, cancellation, account stop/removal or restart, and then publish an invalidation. Arm the listener before beginAuth. Forward begin/submit/cancel to typed auth operations for the account's verified owner. Begin accepts manifest methods when auth.interactive is active. Submit must match the current flow and step ID. Resend repeats beginAuth for the selected method. QR data is rendered as a payload. Keep submitted values and step data out of logs and persistent storage. If the bridge itself misses an ephemeral step, clear the affected cached flow, emit reset and let the user begin again.

Map validation and bad cursors to invalid_request, missing targets to not_found, missing capabilities to unsupported, rejected state transitions to conflict, transient host/service failures to unavailable, and unexpected failures to internal. Error messages shown to the UI must omit plugin dumps, credentials, local paths and request bodies.

## Pane integration

The shell passes the same CoreClient instance to named components ChatListPane, ThreadPane and Composer using the exported props. It owns selected account and selected chat, clears the chat when switching accounts, and mounts Composer once beneath ThreadPane. ChatListPane reports a selected ChatSummary through onSelectChat. ThreadPane and Composer receive that same chat, or null for the empty state. On receipt of updated chat rows the shell keeps the selected summary current. A successful enqueue appears through the committed outbox and history invalidations.

## Stored polls

ADR 0006 adds optional `Message.poll: PollSnapshot | null`, projected from confirmed
stored polls. A snapshot contains nullable `id`, literal `question`, `options`
(`id`, `text`, nullable unsigned decimal `votes`, nullable `chosen` and `correct`),
nullable unsigned decimal `totalVoters`, `closed`, `multiple`, `quiz`, `anonymous`,
nullable `closeAt: Millis`, nullable `solution`, and `solutionEntities`. Sparse values
stay null. Correct answers and solutions are redacted until a quiz is closed or a
server-reported personal choice is true. Deleted and provisional polls are omitted.

Exactly three typed operations return `{ poll: PollSnapshot | null }`:

- `votePoll({ thread, messageId, optionIds })` submits distinct opaque stored option
  IDs. Single-choice polls accept at most one. `[]` explicitly retracts a known
  normal-poll choice; quiz retraction and answered or unknown-choice quiz voting
  are rejected. No vote is sent while displaying or selecting an answer.
- `closePoll({ thread, messageId })` requests closing a confirmed outgoing,
  nonforwarded poll. The server decides actual rights.
- `refreshPoll({ thread, messageId })` reads that exact stored target through
  `messages.get`, including an older message outside the latest history page.
  It changes no history cursor or gap and never implies deletion for a missing result.

All three enforce exact account/chat/topic ownership and a running account. Writes
share the existing action lock and live method capability checks and also require
`messages.get` for recovery. Returned real messages must match the target and any
known poll ID, and use typed ingest. An absent message or absent returned poll is
legal and returns null without fabricating choices or closure. Ambiguous writes
use `outcomeUnknown`; both transports and development worker failures classify
vote/close as writes and refresh as a read. Nothing automatically replays a vote.

The poll panel captures its target independently of latest-history invalidations.
Every freshly opened panel requires an explicit targeted refresh before writes,
including after a chat/account switch or closing and reopening. It retains no
unbounded session registry and never reads on render. Missing confirmations and unknown outcomes block further writes until an explicit
targeted refresh reports a poll. Cached reloads cannot release that block. The user
reviews the reported state before choosing another action. Pending responses cannot
update a different account or a panel that has unmounted. Creation controls and a
new outbox representation are outside this slice.


## Basic text replies (ADR0024, verified)

No new operation or plugin API method is added. HistoryPage returns required
nullable ownerContext `{accountId, sessionId, contextToken}` from its original
History account generation. The App retains at most128 live generations, without
leases or persisted tokens. Context remains stable across pages and ordinary
stop/start; revocation/account replacement permanently invalidates it. A null
context disables new reply selections without affecting ordinary history.

Message adds required nullable replyTo `{messageId, chatId: string | null}` from
stored safe reply metadata. The renderer does not route to another chat or
fetch a preview. An outbox echo describes the requested reply, not independent
platform acknowledgement.

enqueueText optionally accepts replyTo `{messageId, rowKey, ownerContext}`.
Null/omitted keeps plain text behavior. Both nested objects reject unknown fields;
quoted text/chat overrides are not accepted. The original generation is resolved
before the existing bounded owned job and its matching lease is held through the
actual writer. The same transaction as enqueue/echo checks the exact confirmed,
nondeleted/nonscheduled same-conversation/topic target and destination rights.
Basic replies do not require quote_reply or a running account. Failure/unknown
acceptance preserves the draft/selection and never causes automatic re-enqueue.
Successful validated acceptance clears only the submitted draft revision.

## Pinned-message previews (ADR0026, isolated implementation)

`listPinnedMessages({thread, limit, cursor})` is a read, bringing CoreOperations
to37. Limit is1..100; cursor is null or a bounded opaque plugin continuation.
The result is `{thread, items: PinnedPreview[], nextCursor: string | null}`.
Each preview has messageId/topicId, in/out direction, decimal-millisecond sentAt,
nullable senderName/text/mediaKind/attachment and entities. Attachment uses the
existing safe Attachment fields. ADR0037 adds optional nullable `cachedContext`
as a bounded read-only cached-navigation proof; it is not rowKey, History
ownerContext, a raw path or cached-message action authority. Unknown directions, foreign/duplicate IDs and
malformed pages refuse rather than return a successful empty list.

The App requires the exact `pins.list` capability and original running account.
One owned service admits four jobs. It captures the actual Accounts generation
before network, retains no storage lease across RPC, and reacquires only that
original binding for projection and destination identity checks. Actual worker
permits/directory ownership survive caller loss. Shutdown cancels network but
still awaits the original Host reply/timeout, then drains actual metadata work
before Core teardown. This operation sends no receipt and performs no cache,
reference, folder or outbox write. Ghost mode does not prohibit this read.

The panel requests32 rows, with at most eight pages/256 previews per review.
Refresh and Load more are explicit. A short page with a cursor is not exhaustion;
the review cap reports that more messages may exist. Account/run unavailability
clears previews and invalidates late replies. Caption text is escaped rich text;
spoiler attachment names/details need an explicit Reveal, reset on metadata,
scope, account or panel changes. Text/file drafts remain independent.
The original preview panel passed the combined cloud gate46316723398. ADR0037
adds only navigation to an already cached message (see below); media IO and
remote-message materialization remain separate work.

## Observed own and sender profiles (ADR0027)

Two reads bring CoreOperations to39: `getOwnProfile({accountId})` requires
`profile` and calls `profile.get`; `getSenderProfile({thread,selection})` requires
`contacts.info` and calls `contacts.info`. Selection is the strict existing
`{messageId,rowKey,ownerContext}` History selection. The sender ID comes only from
the exact confirmed stored row under its original Accounts observation; frontend
user IDs/names are not accepted. The row, sender, topic and generation are checked
again after RPC. A whole-chat selection may refer to its actual topic message.

Both return `{accountId,profile:ProfileSummary}` with required non-null profile.
Summary has required userId/displayName (observed name may be empty), plus required
nullable firstName/lastName/username/phone/bio/birthday/isBlocked/isContact/isPremium,
commonChatsCount and status. Count is an unsigned u64 decimal string; status is
`{state,lastSeenAt,until}|null` with signed i64 decimal-millisecond times or null.
Only safe observations are projected; avatar paths, ext, hashes and write tokens
are excluded. Missing or unsupported profiles fail instead of returning null.

These reads share the pinned service's actual four-job pool, original Host run
and capabilities, short metadata leases and real cancellation/shutdown settlement.
They perform no profile/cache/outbox writes or receipts. Ghost mode allows reads.
Cards offer explicit Refresh/Close, show literal observed text, preserve drafts
and invalidate on account/run/History/target changes. Anonymous/channel senders
may be unavailable; there is no inferred group fallback or photo IO. Subscription
registration must succeed before initial or manual reads are admitted.

## Shared media discovery (ADR0028)

`searchMedia({thread,kind,query,limit,cursor})` adds one read (CoreOperations40).
Kinds are photo/video/music/voice/document/link/gif/round. Query and cursor are
required nullable fields; query is literal UTF-8 text up to8192 bytes, limit1..100,
cursor nonempty up to4096 bytes. Null query is distinct from empty string. Return
`{thread,kind,query,items:PinnedPreview[],nextCursor}` with required nullable cursor.
These are safe remote previews with no rowKey, History context, paths or media IO
permission. Native link hits need not contain an attachment.

The exact media.search capability and its kind parameters gate calls: true or
omitted/null kinds defaults to six basic kinds; explicit[] supports none;
gif/round require explicit listing. Unknown strings do not invent support and
malformed typed parameter lists are unavailable. This read shares the existing
four owned preview/profile jobs, original Accounts/run/caps checks, short metadata
leases and real Host cancellation settlement/drain. No cache/reference/outbox
write, typing or receipt is issued. Ghost permits discovery.

The conversation panel watches account changes before reads, uses explicit
Search/Refresh/Load more and validates exact echoed scope/filter/query. Editing
inputs invalidates pending generations and leaves actual pending admission held
until settlement. It preserves independent text/reply/file drafts. Results are
bounded to eight pages/256 previews; short/empty pages with a fresh cursor still
continue. Repeated cursors/duplicate IDs/malformed data fail honestly. Caption and
attachment spoilers reset on result/scope/metadata changes. Preview opening,
remote download/save and history navigation require separate reviewed bindings;
this panel does not fabricate cached-message authority or enable those actions.

## Group member observations (ADR0029)

`listChatMembers({thread,filter,limit,cursor})` is one read (CoreOperations41).
Thread is an existing whole group/channel with topicId:null; filters are all,
admins,banned,restricted,bots. Limit is1..100 and cursor required nullable text
up to4096 bytes. Only frozen members.list is called, with query:null and members
capability; the App does not offer member search or accept a native member ID.
Return `{thread,filter,items,nextCursor,total}`. Total is a required nullable u64
decimal native filtered observation, never an exhaustion oracle. Each safe item
has required userId/known role plus required nullable displayName/firstName/
lastName/username/isBot/isContact/rank/joinedAt (signed decimal milliseconds).
Phone, inviter ID, raw rights/ext and avatar paths are not projected.

The existing shared four-job service preserves original Accounts/run/capabilities,
whole-chat identity, real Host settlement and metadata drain. No member/contact/
cache/reference/outbox write or receipts occur. Panels watch before reads, retain
actual pending admission across invalidations, use explicit filter/Refresh/Load
more and a maximum eight pages/256 members. A topic view explicitly requests its
parent group. Missing names stay unknown; names/rank/usernames are literal text.
No admin/member actions, IO or profile/navigation authority is created, and drafts
remain independent. This layer may be verified with the media layer in one full
functional gate; neither is promoted on a partial result.

## Actual cached forum topics (ADR0030)

Two reads bring CoreOperations to43. `listChatTopics({thread,source,limit,cursor})`
uses a whole-chat parent, cache|remote source, limit1..100 and required nullable
opaque source/parent/original-owner cursor. Return `{thread,source,items,nextCursor}`.
`getChatTopic({thread})` addresses one actual cached topic and returns TopicSummary
or failure. Neither accepts a Topic DTO or writable rights. ChatSummary adds
required nullable isForum. Cache/Get work offline/disabled for existing known
ordinary forums, without native capability. Remote needs current topics run/caps.

TopicSummary has actual topic thread, literal title; required nullable iconEmoji,
iconCustomEmojiId, RGB iconColor, signed decimal lastMessageAt and literal
lastMessagePreview;
isGeneral/pinned/closed/hidden booleans and nonnegative decimal cached counters.
No draft/ext/path/hash/History context is exposed. Counters are cached values,
including creation defaults, never a complete fresh native inventory claim.
Bounded SQL keysets preserve null/tie ordering. Remote pages validate all rows and
DB integer ranges, strip draft/ext and use the actual owned Core partial-ingest
transaction before returning selectable cached rows in native page order. Original
owner/run/caps/stop/parent checks occur inside transaction and before commit;
unseen topics and drafts survive, no complete:true or preview Message ingest.
Actual shared four-job/Host/metadata lifetime and shutdown settlement remain.

Committed topic changes emit App `{kind:"topics",accountId,chatId}`. It refreshes
cached/history metadata while preserving strict lifecycle invalidation; a remote
page does not discard its own reply merely because its commit notified the cache.
The picker starts with cached rows, explicitly refreshes remote, bounds review to
eight pages/256 rows, and offers Whole chat. Selection remains separate from the
parent list and is revalidated by getChatTopic; missing/gone/non-forum returns to
parent. Unknown verification disables sending; parent denial/closed topic also
disables it. Otherwise nullable parent canPost is retained. Existing full-thread
text/reply/file drafts stay independent; selecting real topics uses ordinary
History/composer. Opening picker issues no receipt/typing/draft sync or icon IO.

## Forward a message within an account

`reviewMessageForward({thread,selection,query})` binds an original History
selection to a list of eligible cached chats owned by that account. Up to 100
results are returned per search. `more` indicates that a narrower search can
find additional matches. The returned context authorizes one choice from that
list and expires after three minutes.

`forwardMessage({thread,context,targetChatId})` forwards the single original
message to the selected whole chat. The request keeps the platform defaults for
sender attribution and captions. Forum destinations require a topic selector
and are omitted here, along with gone, restricted and explicitly read-only
chats. A successful response saves the confirmed outgoing message against the
original destination. After an uncertain response, check the recipient chat
before trying again.

## Global appearance, language and notification preferences

[ADR0031](adr/0031-global-appearance-and-locale.md) adds exactly two operations,
bringing `CoreOperations` to45: `getAppPreferences({})` and
`saveAppPreferences({expectedRevision,preferences})`. Both return
`{revision,preferences}`. Revision is a canonical u64 decimal string, never a JS
number. Preferences has six required fields: `theme` (the exact palette ID),
`accent` (six-digit RGB), nullable `incomingBubble`, nullable `outgoingBubble`, and
`locale` (`en` or `ru`), plus `notifications` with `enabled`, `reactions`,
`sound` (booleans) and `excludedAccounts` (at most 64 unique valid account IDs).
New saves require the notification subdocument; old appearance-only clients must
reread and retain it before saving. Colours normalize to lowercase `#rrggbb`. Unknown fields,
missing nullable fields, invalid values and revision overflow fail.

The optional `appearance` object controls the application's chat layout. It has
seven required fields when present.

| Field | Values | Default |
| --- | --- | --- |
| `avatarShape` | `classic`, `circle`, `rounded`, `square` | `classic` |
| `bubbleRadius` | 0–28 integer pixels | `13` |
| `messageTextSize` | 12–24 integer pixels | `14` |
| `bubbleWidth` | 55–100 integer percent | `84` |
| `animationDuration` | 0–400 integer milliseconds | `150` |
| `compactChatList` | Boolean | `false` |
| `chatBackground` | `plain`, `dots`, `grid` | `plain` |

A save that omits `appearance` keeps the prior stored value. Older stored
records use the visual defaults. The background patterns use theme canvas and
foreground colours. Reduced motion disables UI animation regardless of the
stored duration.

[ADR0035](adr/0035-named-palettes-and-accent-presets.md) expands theme IDs to
`dark`, `light`, `day`, `day_blue`, `sakura`, `sunrise`, `lavender`, `night`,
`night_green`, `midnight_violet`, `deep_forest`, `ocean`, `rose_night`, `amoled`.
The `system` preference follows the current desktop color scheme using the
classic dark or light palette. A system change updates the visible theme without
writing preferences, changing the accent, or clearing explicit bubble colours.
Classic `dark`/`light` retain their exact old maps and are never aliases for named
palettes. Selecting a palette preserves the current accent and explicit bubble
overrides. Eight suggestions persist only their exact RGB; custom colours remain
custom. Using the palette's own accent is a separate explicit preview action.

The global settings key `app.preferences.v1` stores a versioned document below 8192 UTF-8 bytes.
An absent row reads revision0/dark/#9dd6c4/null/null/en without writing. Strict v1
documents accept only the two classic IDs and remain byte-for-byte unchanged on
reads. Historical v1/v2 records without notifications read enabled messages, reactions
and sound with no account exclusions; reads never rewrite those records.
Strict v2 documents accept the fixed palette IDs and `system`. Only an explicit successful CAS
save writes v2, even for a classic palette. Neither is a database migration.
Duplicate/unknown/missing fields and invalid or future-version documents are
preserved and fail both Read and Save; they never downgrade to defaults.
Save compares the expected revision and changes only that settings key in one
transaction, preserving unrelated settings and accounts. One actual save and four
reads may be admitted; caller loss does not release an active worker. Shutdown
drains actual work before closing Core. No account or plugin capability is needed.

The optional `trackLastSeen` preference defaults to off. With tracking enabled,
`getLocalActivity({thread})` returns the exact DM peer's cached native status and
up to ten local sightings, newest first. Other chat kinds and disabled tracking
return null. `clearLocalActivity({thread,userId,incarnation})` checks the DM and
peer from that snapshot before clearing that account's local rows for the user.
Both operations stay local. Disabling tracking hides existing and imported rows.
Imported reactions remain visible when tracking is enabled. Current connectors
provide reactor snapshots, which do not establish an individual reaction event.

A committed save emits only `{kind:"preferences"}`. It is not an account, history
or lifecycle invalidation. Subscribe before reading. Keep local preview/draft and
committed values separate; a lost reply requires an actual reread, never an
automatic replay. A concurrent update retains the draft and requires review. Cancel
restores the latest committed value; Restore defaults only edits the draft until
explicit Save. Preferences remain available with zero accounts and offline.

Theme tokens keep surfaces, canvas, avatars and both bubble fills independent of
accent changes. Bubble overrides affect their respective direction; both message
directions remain left-aligned. Foregrounds follow actual fill contrast. The
complete typed RU/EN catalog changes application-owned controls, notices and dates;
user/platform/schema content stays literal. Changes preserve selected topic,
text/reply/file drafts and pending operations. Native Open/Save titles follow the
committed locale, with no new renderer paths, locale arguments or IO authority.

## Saved-message search and exact cached navigation (ADR0032)

One new read brings `CoreOperations` to46:
`openCachedMessage({thread,messageId,limit,context?})`. Limit is1..100. It returns
an actual `HistoryPage` whose additive nullable `target` is exactly the requested
message ID, present once among real stored Messages. It never substitutes Latest,
a nearby timestamp, another topic or a remote preview. Missing stored targets
fail; saved local echoes and tombstones retain their normal denied actions.

Existing `search({thread,query,offset,limit,utcOffsetMinutes,context?})` keeps its
numeric offset and old mandatory fields. Omitted context is a legacy standalone
read with fresh ownership and its existing pagination semantics. Explicit null
starts a bounded session at offset0/limit32. A string continues that same original
session with the next issued offset, exact thread/query/time zone and limit32.
Missing/null request presence is significant. Responses add nullable `context`
and `invalidFilters:string[]`; the new panel requires both and a real session
token. Legacy consumers may ignore these additive fields.

Sessions permit eight pages/256 issued hits, one pending page each, expire after
five minutes and are capped at128. They retain logical original-owner, target and
issued-row identities, never a lease or IO authority. Continuations and exact open
with a token cannot adopt a recreated owner or replaced target. Lost page replies
require explicit Search again. Successive offsets use separate cache snapshots;
concurrent ingest may shift results, so the panel deduplicates and claims neither
completeness nor a persistent snapshot. Unknown filter keys remain literal text;
invalid known filters and ignored chat-scope `in:` filters are displayed as
ignored diagnostics, never silently presented as applied.

The App shares four actually owned safe-read jobs through metadata, SQL and final
History projection, including caller loss and shutdown. SQL validates original
binding/conversation/topic identities inside its read snapshot. The narrow Core
History helper resolves `(sent_at,rowid)` and exact target/neighbors/gaps in one
snapshot without Host, writes, receipts or gap filling. Its ordinary ownerContext
supports later independent action checks; search snippets never become Messages.

The UI subscribes before explicit Search/Load more/Open, validates literal UTF-16
snippet spans, preserves full-thread text/reply/file drafts and active jobs, and
focuses the actual history row. Back to latest reads saved latest history; focused
scrolling does not fetch remote pages. Query/account/topic/lifecycle changes reject
late replies. Preference events only relabel. All controls and notices have RU/EN
coverage. Remote search and remote preview hydration/media IO remain separate.

## Ordinary forum topic management (ADR0033)

Three mutations bring `CoreOperations` to49: `createChatTopic`, `editChatTopic`
and `pinChatTopic`. Each requires an `actionContext` from a successful remote
`listChatTopics` page. Cache/offline pages return null; old fixtures may omit the
additive field. Proofs bind the original owner, parent, issued topic rows, run and
capability identity. They expire after five minutes, are capped at128 without
live eviction, hold no leases, and permit one actual attempt. Full proof capacity
leaves browsing available with null proof. Busy non-admission consumes nothing.

Create accepts a whole-parent thread, literal nonblank UTF-8 title up to128 bytes
and a required one-of-six numeric native RGB color. Edit accepts an actual topic
and exactly one non-null patch field: title, closed or hidden; hidden is General
only. Pin accepts an actual topic and required boolean pinned. Unknown fields and
wrong/null types fail. Success is the existing safe TopicSummary, with exact
scope/title/color/requested fields after original-owned canonical materialization.
No direct emoji-ID picker/reset, topic deletion or forum conversion is exposed.

The shared four actual jobs and nonwaiting per-forum slot survive caller loss
through native settlement, metadata and final projection. A consumed proof is
never replayed. Create has no frozen client ID: loss after dispatch may mean a
real topic already exists. No retry or title-based identity deduction is safe.
The UI retains the original form, offers explicit Reload, and treats another
creation as a separate intention. Successful creation offers explicit Open only
in the current matching scope; it never switches topics or sends implicitly.

Native edit/pin success attests mandatory acknowledged verified metadata, even
for an already-matching no-op. App also checks actual original-owned stored scope
and desired fields; Change events or timestamps are not invented ACK receipts.
Frozen Empty ignores object extensions; false/null/missing/list/scalar RPC
results fail instead of being normalized to successful Empty. Real SDK ACK-window
and native NDJSON regressions cover this boundary. Missing canonical state or
post-dispatch transport/owner/run/projection failure is outcomeUnknown.

Own topics-cache invalidation marks pagination/proofs stale without discarding a
valid pending mutation reply. Hard lifecycle/scope/disposal epochs reject late
receipts and prevent same-ID resurrection. Text/reply/file/topic drafts remain
separate, and preference changes only relabel. All controls have RU/EN and
responsive/keyboard checks. Generic custom-icon known-clear synchronization and
the native icon catalog remain explicit unfinished parity work.

## Preview to exact cached navigation (ADR0037)

The operation count remains49. Both pinned and shared-media `PinnedPreview`
items add optional nullable `cachedContext`. Missing/null means preview-only.
Nonempty proof is an opaque read context, at most4096 bytes, repeated on at most32
exact cached targets of that native page. The original projection snapshot binds
the actual owner, conversation/topic and row birth/identity; no ingest or reference
write occurs. One logical context per eligible page shares the search registry's
128-entry capacity and absolute five-minute expiry. Contexts retain no lease,
database snapshot, worker permit or directory lifetime. Original native run and
handshake/capability identity also fence issuance and redemption.

Explicit Open saved message calls the existing `openCachedMessage` with that
exact non-null context and the selected parent thread. It returns normal real
History with an exact target and newly registered History ownerContext. Whole
chat stays whole chat for topic hits. Expired/replaced/foreign proofs fail and
never fall back to the fresh omitted/null form. Preview tokens cannot continue
search pagination, authorize message actions/media IO, or expose raw cached paths.

Both panels share actual pending-open admission and the History navigation epoch.
Close, query/filter/refresh and lifecycle changes invalidate adoption while the
actual request retains its admission until settlement. Only validated success
closes the modal and focuses the stored History row; failures retain the panel
and drafts. Pinned now registers its real watch before its initial read and
retains pending reads across invalidation/close. No remote hydration, receipt,
automatic gap fill, file send, viewer/download or save is added.

## Original-issued common chats and user blocking (ADR0038)

Three operations bring `CoreOperations` to52. They share the existing four actual
App jobs, no queue, original owner/run/capability fences and real shutdown drain.
No plugin/SDK contract changes, contact/profile cache writes, typing or receipts.

- `listCommonChats({accountId,userContext,limit})`, required limit1..32, returns
  `{accountId,userId,items,coverage:"prefix",limit}`. Each item has `chatId`,
  `kind:"group"|"channel"`, required nullable `title`, `username`, `isForum`.
  Only an issued sender-profile context chooses the user. This is one bounded
  native prefix, not a complete list: no total/complete/end/next cursor or chat
  materialization. Display "Up to N common chats; the list may be incomplete"
  even when short/empty. Do not select another conversation from this result.
- `listBlockedUsers({accountId,limit,cursor})`, required limit1..32 and required
  nullable cursor, returns `{accountId,items,nextCursor,userContext}`. Rows have
  userId and required nullable displayName/firstName/lastName/username/isDeleted/
  isBot. ID-only users remain unknown, not guessed names/deleted flags. Native
  non-user blocked peers make the whole page unsupported. No phone, avatar,
  extension or raw native cursor is projected. Pages can be short/empty with a
  genuine nextCursor; the review is bounded to8 pages/256 rows with a visible cap.
- `setUserBlocked({accountId,userId,userContext,blocked})` returns null after
  original-run frozen Empty attestation and a real final bound target check.
  blocked is a strict boolean that differs from the issued observed state.
  A sender proof with unknown blocked state cannot toggle. A blocked-page proof
  authorizes only Unblock of a user actually issued on that page. No arbitrary
  user IDs, raw RPC, inferred permissions or optimistic displayed-state patch.

`ProfileView.userContext?:string|null` is the only additive profile observation.
Own/self cards and unknown current-run self identity remain read-only. Issuance
uses actual original-run Host.me.id, never persisted me_user_id alone or UI labels.
A sender proof stores only original owner/run/caps, known self ID, exact original
message/sender/parent/topic identities and observed blocked state. A blocked-page
proof stores original controls, bounded issued IDs and native continuation metadata.
A known self row in a native blocked page makes the whole result malformed.

Proofs/continuations share a bounded128-entry registry, expire after5 minutes and
retain no storage binding, worker/directory lease, snapshot or Host handle. A full
registry yields null terminal action proof or refuses a page whose genuine next
cursor cannot be represented; it never evicts live proof or invents end/fresh-owner
fallback. Continuation is single-use after actual admission; a lost page needs
explicit Refresh. Count, duplicate/cycle and128KiB projection bounds are enforced.

Mutation global/per-user contention consumes no proof. Actual admitted writes use
one nonwaiting per-user guard across profile/list, retained through real native
settlement and final blocking checks after caller loss. Admission consumes the
write authority and revokes account-wide old user proofs/blocked continuations.
Definite trusted native refusals stay ordinary; unknown markers override codes.
Any possible-write lost/malformed reply or post-write target/control/storage loss
is outcomeUnknown. No automatic retry/replay or automatic post-write profile read.
No coarse own-success account event is emitted: the UI's shared write ledger stales
its relevant readers while preserving the receipt of this actual explicit action.

Subscribe before read/action and retain actual pending admission across Close and
reopen. Show explicit confirmation and immutable submitted account/user/desired
state. After success or unknown, disable further writes until an explicit fresh
read; show the previous state as an old observation instead of flipping it from
the request. Native independently confirms current state or a genuine no-op.
The same original Host self ID is checked around awaits and final metadata reads;
missing/changed identity revokes authority. Host's accepted actual Starting
transition clears prior me, including same-owner stop/start and replay; rejected
duplicate starts preserve the genuine active-run identity.

Common/list/confirmation controls preserve the selected account/platform/thread,
text/reply/caption/Ready/unknown send/outbox state. Preferences relabel/restyle
without issuing work. English/Russian and reachable375x667 keyboard/pointer
controls are required; no cross-platform thread merge or new media IO is implied.

## Local conversation export

`exportChat({thread,format})` exports the originally selected chat, or its
selected topic when `thread.topicId` is set. `format` is `html` or `json`.
The original native save dialog supplies the destination. The renderer never
receives the destination or the exported bytes. Success returns
`{status:"saved",messageCount}`; cancelling the chooser returns
`{status:"cancelled",messageCount:null}`. A destination may only be created
once, and a publication with uncertain durability reports an unknown outcome.

Exports contain locally cached, confirmed ordinary messages in chronological
order, plus sender, timestamp, topic and attachment kind when available.
The export excludes deleted, suppressed, scheduled and unresolved local
messages. It makes no platform requests and carries no attachment bytes,
storage paths, profile data, or plugin extension payloads. HTML is a standalone
escaped document. JSON includes explicit `localCache` coverage and version 1.
The feature refuses exports larger than 32 MiB or 250,000 messages.

## Bounded cached media viewer (ADR0039)

Two additive operations bring the candidate App surface to54. This feature still
requires the combined native/UI/FD cloud gate before being called verified.

- `openCachedMedia({thread,selection})` uses the existing exact History selection
  `{messageId,rowKey,ownerContext}` and returns only
  `{sessionId,kind,mime,byteLength}`. Kind is image/audio/video, size is an actual
  canonical decimal byte length, and the random lower-hex128-bit token is local
  to this application process. Cached original owners work offline and disabled;
  no native request, download, receipt, ingest or cache write is performed.
- `closeCachedMedia({sessionId}) -> null` revokes local access and is idempotent
  for a syntactically valid unknown token. It does not certify that an already
  running filesystem syscall finished or that delivered WebView bytes vanished.

Opening requires an eligible original cached message, exact row/parent/topic
incarnation and media fingerprint/path, a genuine Accounts binding and actual
held safe cache descriptor. Actual headers must identify JPEG/PNG/WebP, supported
MP4/WebM/Ogg/MPEG-audio/WAV containers and agree with the selected category and
reported MIME when supplied; HTML/SVG/unknowns refuse. Raster dimensions are
bounded to32M pixels. Codec decoding can still be unsupported by the WebView.
The first slice is Linux-only,64MiB per actual file, two actual sessions and four
actual owned jobs,60s idle and30min hard expiry. Explicit Download/Save are separate.

The internal public Rust seam `App::cached_media_response(CachedMediaRequest)`
accepts only an opened token, optional one bytes range and HEAD flag; it returns
`CachedMediaResponse {status,content_type,content_length,content_range,body}`.
This is not a JSON operation or arbitrary file/URL access. HEAD ignores Range;
full GET is a complete bounded200 body; a genuine single-range206 is capped to
1MiB with truthful bounds; invalid/unsatisfiable ranges416. No auto replay or
physical-write outcomeUnknown is added to these reads. Native Tauri owns trusted
main-origin/route/CSP checks; tokens never turn into asset/file URLs.

ADR0043 amends playback transport for actual WebKitGTK support. Images retain
the guarded native scheme. Audio/video use native-only `cached_media_bytes`
with actual injected main-window/origin checks and exact MIME/length checks;
the SAME full-GET worker returns real raw binary IPC, never JSON/base64 or paths.
The optional adapter-only async `cachedMediaSource(descriptor)` hook constructs
owned local Blob resources; internal WeakMap provenance binds each resource to
its exact descriptor. Its URL/dispose callback is not an App JSON DTO. Ordinary
WS has no hook. The shared actual open lane covers binary materialization and
late cleanup; Close/reset/owner change clears the player before resource disposal
and also requests native revocation. No autoplay, HTTP server, external player,
network fetch or new App operation is introduced. CSP adds blob only to media-src.
These full-file buffers/decoder copies are bounded per file, not a global RSS cap.

Sessions retain actual file/StageReadScope/account binding/directory ownership.
Owner revocation, idle expiry, close and storage failure release registry owners;
held workers retain their real descriptors through actual completion after caller
loss. The application revokes and drains all such jobs before Core teardown.
Neither a metadata read callback, DirectoryLifetime nor a negative read scope
is a source-reader closure/retirement/quota/cleanup grant.

Feature `native-media-smoke` alone exports the Rust-only
`CachedMediaSmokeAsset` and `App::cached_media_smoke_fixture` for the isolated
native smoke executable: at most three static synthetic assets, fixed temporary
paths, MemorySecretStore/an offline History account and genuine History open
parameters. ADR0048 also starts one separate synthetic base-stickers-only peer
and returns an account-only recipe; the harness obtains its preview proof via
actual listStickerChoices before openStickerThumbnail. The constructor opens zero
viewer sessions. Normal constructors and JSON cannot access it.

## Contact lookup and explicit editing (ADR0040)

The candidate adds exactly three operations (App57 after its54-operation parent):
`lookupUsername({accountId,username})`, `lookupPhone({accountId,phone})` and
`setContact({accountId,userId,contactContext,change}) -> null`. Lookup is a bounded
explicit read and never imports/upserts a contact or chat. It returns the exact
nullable safe LookupContact/LookupConversation projection in ADR0040; both-null
means not found or unavailable, not a phone-registration claim. No query is
retained in proof storage or copied into the discovered phone. Phone attempt
cooldown is native-authoritative and no automatic retry/debounce is added.

Contact authority is separate from userContext and optional on sender ProfileView;
own profiles remain read-only. A genuine original-run nonself identity, known
membership and contacts.edit capability are required. A separate128-entry/fixed5min
contact registry retains no query/name/phone/payload/lease, shares the same actual
four jobs, per-user guard and account invalidation epoch with blocking controls.

`change` is strict add/edit with three required preserve/set field intents, or
remove alone. Preserve OMITs the native field; set forwards only explicit literal
validated input. Remove sends no name/phone fields. No clear/null/empty workaround
or no-change edit is accepted. Existing hidden fields can cause native Unsupported
before write; new missing fields have only the separately documented native new
contact initialization semantics. Actual object Empty plus final original-bound
source check confirms the method, not refreshed details. Possible-write uncertainty
is unknown and authority remains consumed until an explicit fresh observation;
there is no cache patch, invented change event, automatic lookup or replay.

## Account privacy, two-step verification and ghost mode

`getAccountPrivacy({accountId})` returns `{accountId,rules}` with literal `key`,
`label`, `value` and `choices` for each observable rule. `setAccountPrivacy`
accepts `{accountId,key,value}`. Telegram returns rules representable by the
scalar audience contract and checks the current rule again before changing it.
Manage Telegram's custom exception lists in Telegram.

`getAccountTwoFactor({accountId})` returns `{accountId,enabled,hint,hasRecoveryEmail,limit}`.
`setAccountTwoFactor` accepts `{accountId,currentPassword,newPassword,hint,email}`.
An absent or empty new password requests removal. A recovery email can require an
`email_code` step under the `two_factor` flow. Submit it through `submitAuth`.
The original request waits for the confirmation and the native password status.
The app keeps the password, email and code in transient request state. For
Telegram, `limit` can indicate Passport data (`passport`), an existing email
challenge (`pendingEmail`) or an unavailable password algorithm (`algorithm`).
These settings can be managed in Telegram. A write with an uncertain result
requires a fresh read before another attempt.

`getGhostMode({})` and `setGhostMode({enabled})` return `{enabled,limitedPlatforms,deliveryIncomplete}`.
The toggle is stored separately from appearance preferences. The host checks it
before it queues any outgoing receipt or typing frame and includes it in future
account starts. Eligible running plugins receive `ghost.apply`. The platform
list identifies accounts whose plugins lack full offline support. Telegram can
still show you online briefly after sending. [Telegram FAQ](https://telegram.org/faq#q-who-can-see-me-online)

## Original-owned account sessions (ADR0041)

The candidate adds exactly `listAccountSessions({accountId})` and
`terminateAccountSessions({accountId,sessionContext,sessionId}) -> null` (App59
only after its dependent57-operation parent is verified). `sessionId` is REQUIRED:
explicit null requests all ACTUAL other sessions, while omission is invalid.
Non-null targets must be exact issued IDs observed noncurrent. The current
session is never terminable through this surface. All-other confirmation cannot
promise only the devices/count shown in an older list.

`AccountSessionsView` contains accountId, items and nullable sessionContext. Each
item has exactly eleven fields: sessionId/device/platform/app, nullable
ip/country/location/createdAt/activeAt/official, and required current. Times are
signed decimal UTC milliseconds (native zero epoch stays `"0"`; raw absent date
stays null). No numeric JS conversion, raw auth hashes/keys/TTL/ext/path, inferred
location/device or native-session-file access is exposed. Whole bounded lists
require exactly one current row: empty/duplicate/missing-current/excessive or
malformed results refuse, never turn into a different apparent complete list.
Limits are256 rows,4096 UTF-8 bytes per text and128KiB whole projection.

Fixed5min/max128 lease-free metadata contexts retain original genuine owner/run/
caps/self plus issued ID/current flags only. Null Host self identity yields a
useful read-only list. Four actual owned jobs are shared with pinned/profile/
contact reads. Termination adds a separate nonwaiting account guard; it consumes
proof only after real admissions, revokes earlier session scopes/held-list
adoption and refuses new same-account lists while active. Busy/fifth jobs do not
queue or consume a context. Contact/block write guards are independent.

One frozen native termination and genuine object Empty attestation are followed
by the actual original-bound final callback/control check. App adds no cache
patch/event, identity fanout, receipt or file modification. Known refusal stays
ordinary; marker-first possible-write loss/decode/control/storage uncertainty is
outcomeUnknown. Old observations remain previous until explicit fresh read; no
automatic list, reissue, retry or replay. Caller loss/Close/shutdown cancellation
retain actual Host wait, callback/binding/account guard and directory ownership
until the same owned job settles; those jobs drain before Core teardown.

## Original-owned bot commands and reply previews (ADR0042 candidate)

The candidate adds exactly two reads (App59→61):
`listBotCommands({source})` and
`listMessageReplies({thread,selection,limit:32,cursor:string|null})`. All fields
are required; absent cursor is invalid. The source is either
`{kind:"sender",thread,selection,scope:"private"|"conversation"}` with a genuine
History selection, or `{kind:"lookup",accountId,botContext}`. Sender commands
resolve the actual cached sender; they do not assert bot classification. Lookup
commands require a purpose-specific proof from the genuine lookup observation.
Conversation scope uses only the bound source parent; private scope omits native
chat_id. The response is `{accountId,scope,sourceChatId,commands}`, with nullable
sourceChatId, literal command/description strings and no slash rewriting. There
are at most128 commands,4KiB per string and128KiB per projected result. A genuine
empty command list is distinct from unavailable native command evidence.

Lookup results add optional nullable `botContext`, independent of contactContext.
Only an actually reported nondeleted, nonself bot with known current-run Host.me
and command capability receives it. Unknown contact membership or unavailable
contact editing does not suppress this read proof. Its metadata contains only
the exact resolved user ID and original controls, never the lookup query, phone
or display labels. Other profile/user/contact tokens cannot substitute for it.

Replies require an exact confirmed cached group/channel message, including an
actual topic-create service root without a user sender. The response is
`{source,sourceMessageId,threadChatId,items,nextCursor}`. The actual discussion
peer may differ from the source parent and must be explicitly observed in the
native result; every preview row must match it. Preview fields are messageId,
topicId, direction, sentAt, senderName, text, entities, mediaKind and attachment.
No cachedContext, rowKey, ownerContext, writable thread, media path or navigation
proof is manufactured. Source and actual topic incarnation remain bound even
when the source selection is Whole chat. Invalid direction, peer, UTF-16 spans,
duplicate IDs, changed routing or excessive pages fail wholly.

Bot proofs and reply cursors share one128-entry registry with fixed five-minute
expiry, no live eviction or leases. App reply cursors wrap original native
continuations with source/owner/run/caps/self and bounded seen-ID/cursor metadata;
there is no raw native fallback. Each cursor is single-use after actual shared
four-job admission. At most8 successful pages/256 rows are reviewed. Empty/short
pages with a native cursor remain pageable; the eighth page retains its truthful
opaque continuation even though another read is refused by the review budget.
Null denotes only the observed native query ending. Refresh is an explicit new
read. Contact/block negative source epochs also invalidate lookup bot proofs.

Both operations retain the same actual pinned-service job, DirectoryLifetime
and bound metadata callbacks through Host settlement and final projection,
including caller loss. Original owner, parent, actual topic, message birth,
run, capability identity and current Host.me are rechecked. Shutdown signals
native cancellation and drains real jobs before Core teardown. No receipt,
join, send, ingestion, contact creation, file IO or automatic retry occurs.
Read failures remain sanitized read errors, never write outcomeUnknown.


## Message readers and translation (App63 candidate)

ADR0044 adds exactly two explicit read operations, each with a genuine confirmed
History selection `{messageId,rowKey,ownerContext}`:

- `listMessageReaders({thread,selection})` returns required
  `{source,sourceMessageId,users:[{userId,name,at}]}`. Name/time are nullable;
  signed millisecond times are decimal strings, native zero time stays null.
  Observed empty is `[]`, without a full-readership claim. At most4096 unique
  positive signed64 user IDs and1MiB projected result; no name hydration or
  returned-reader navigation/action authority.
- `translateMessage({thread,selection,toLanguage})` returns required
  `{source,sourceMessageId,toLanguage,text,entities,fromLanguage}`. The target
  is exactly two lowercase ASCII letters, with no locale inference/coercion.
  The observed optional source language remains a bounded literal hyphenated
  ASCII alphanumeric tag (at most128bytes) or null, never a guessed language.
  Literal empty translated text remains empty. Text is bounded to256KiB and
  entities to1024, with known frozen kinds and exact UTF16 surrogate boundaries;
  total projection is at most1MiB. Optional absent entity fields stay absent.

Both reads share the existing FOUR actual metadata jobs and DirectoryLifetime,
original owner/run/capabilities/self and actual chat/topic/message births. The
translation also checks the bounded local text/entities before and after the
native call; this is a replacement guard, not a native source-text echo. The
result is “Translation from the messenger”, not a claim about an old cached
snippet. No history/cache/receipt/event/composer write or media IO occurs.
Each read has a whole60s deadline; cancellation signals the native request but
retains its actual task until settlement. Caller loss/close cannot release the
slot or directory early. Final owned DB projection rechecks the source and live
original run/deadline. Failures expose no partial result or mutation-unknown
claim. Candidate only: full exact-source cloud/native/browser gate pending.

## Ordinary sticker favorites (App65 candidate)

ADR0045 adds exactly two operations. `listStickerChoices({accountId,source})`
accepts `recent|favorites`, requests native recent with limit200 or favorites,
validates the whole response (at most4096 rows/192KiB), and returns only the first
200 safe rows within128KiB. Required shape:
`{accountId,source,items:[{stickerId,emoji,format,width,height}],coverage:"prefix",actionContext}`.
Emoji/width/height and actionContext are nullable; formats are static/animated/video.
The prefix describes an observation, without complete counts or favorite flags.
No native path, thumbnail, pack, premium metadata or media/send authority is exposed.

`setStickerFavorite({accountId,stickerId,actionContext,favorite}) -> null` requires
an original-issued context for that exact opaque receipt. Recent permits explicit
true only; favorites permits explicit false only. It never infers absence from
recent membership or equates tokens from different native reads. The bounded
128-entry registry has fixed five-minute lifetimes and no live eviction; unknown
self/capability or capacity yields a read-only null context. Proofs retain only
original metadata and the exact issued five-field previews, without storage leases.

Both operations use the existing shared FOUR actual metadata jobs/DirectoryLifetime.
The original Host run/capabilities/self are captured before the first await and
bound to the actual owner observation. Account write admission is nonwaiting and
precedes proof consumption; contention preserves an otherwise valid proof. Any
admitted write revokes old account proofs and in-flight read adoption. Caller loss
cannot release its actual job/guard; cancellation/deadline signals the native call
but drains its actual settlement and final original-bound DB callback. A successful
native Empty attests confirmed desired membership; the App does not patch a cache
or reread automatically. Success/refusal/unknown leaves the previous observation
read-only until explicit refresh. Post-dispatch ambiguity is outcomeUnknown with
no automatic retry. No IO, hydration, optimistic membership, install or send occurs.
Candidate only: full exact-source cloud/native/browser gate remains required.

The App run token is the existing Host account-start token; it does not claim to
rotate on every network reconnect. Native Catalog generation is an independent
final fence: a stale opaque receipt after reconnect must fail native preflight,
without ID parsing/re-resolution or a fallback. Already serialized metadata may
remain a historical observation, never fresh membership authority by itself.
App lifetimes cover actual Host settlement and owned metadata callbacks; the
native implementation separately retains/drains its actual work and guards.

## Cached chat folders (App68 candidate)

ADR0046/0047 add exactly three read operations:
`listChatFolders({accountId})`, `refreshChatFolders({accountId,context})`, and
`listFolderChats({accountId,folderId,context,query})`. Every field is required.
The definition view is `{accountId,context,status,items}` with nullable opaque
context, `cached|refreshed` status, and complete safe summaries containing literal
folderId/title, nullable emoticon/unsigned-decimal position, literal kind/matching,
and boolean-or-null isShared. Ordinary later reads always say cached.

List works for an offline/disabled account, including an empty cache, without Host
IO or capability checks. Reusable five-minute contexts bind the genuine original
storage observation and SHA256 of canonical semantic definitions/rules plus only
source=folder pairs. The 128-entry registry never evicts a live context; equivalent
owner/revision may reuse one without extending expiry, and capacity returns null.
Refresh additionally requires current folders+folders.matching, original running
account/self/capability identity and a bounded actual native read. One Core writer
transaction compares the old revision BEFORE wholesale replacement, preserves
chat/local sources, captures the actual new materialization and repeats original
checks before commit. Final projection verifies that NEW revision, never the old
CAS, under the same original owner. No automatic native refresh/retry occurs.

Membership returns `{accountId,folderId,context,query,items,stats,truncated}`.
Each item has `{chat:ChatSummary,folderPinned:boolean}`. Stats known/unknown/
missingExplicit are unsigned decimal counts over cached candidates BEFORE query
and prefix, never remote totals. Telegram exclusions win, then native explicit
includes/pins; nonexplicit cached candidates remain unknown when any category is
enabled. Empty categories are genuinely explicit-only. Default0 routes cached
nonarchived Inbox. Generic matching keeps the three-source explicit union minus
explicit exclusions; pins order existing members only. Unsupported generic state
or category rules and unknown kind/matching refuse rather than guessing.

Query is literal, at most4KiB, trimmed/lowercased against local title/chatId and
preview for matching; the reply echoes the original query. Up to200 known results
and1MiB are returned with truthful truncation, native folder pins first then the
normal cached conversation order. Definition/vector bounds are checked in full
before any safe prefix or commit. The four actual shared metadata jobs own their
DirectoryLifetime/bindings through Host settlement and writer/final projection,
even after caller loss. Folder cache changes emit only `{kind:'folders',accountId}`;
true account/reset lifecycle invalidations remain hard fences. No folder subset
is passed to whole-list reconciliation, no thread/draft is changed, and this slice
adds no folder mutations, dynamic state inference or membership freshness claim.

## One static sticker preview (App69 candidate)

ADR0048 adds only `openStickerThumbnail({accountId,stickerId,previewContext})`, an
explicit read returning the existing four-field CachedMediaDescriptor, always
kind=image with image/png, image/jpeg or image/webp and positive byteLength<=2MiB.
Close uses the existing closeCachedMedia. The proven native ch-media image route
is reused; binary audio/video IPC still rejects images. No path/URL/native document
reference/History selection is accepted or returned by this operation.

listStickerChoices now has exactly SIX required outer fields: previewContext is
nullable independently of actionContext; each item keeps exactly FIVE fields.
The read-only preview proof has its own128-entry fixed5min registry, no live
eviction, original owner/run/caps/knownself/source and exact issued receipt/item.
It requires base stickers only; unknown self produces null without permission
healing. Neither purpose token substitutes for the other. Favorite admission
revokes old preview scope, without changing favorite desired-state semantics.

The existing shared four metadata jobs survive caller loss through native thumb
settlement and actual guarded session adoption. No account-storage binding spans
network IO. Private PathResult is bounded/untrusted, then opened only through the
original account's anchored CacheRead/CacheFile. The purpose target uses no fake
message, History proof, rowKey or stored SQL media. Original scope/run/caps/self
remain checked during all real reads; account and scope revocation close logical
sessions, retaining guards through actual settled work. Existing two native media
sessions and four actual IO jobs remain unchanged, with no eviction/extra queue.
Known undelivered descriptors close on actual waiter loss; finite idle/hard expiry
still bounds delivery loss after a successful local response.

The whole<=2MiB container is inspected: PNG chunk/order/CRC through exact IEND,
APNG refusal, full WebP RIFF/chunks/canvas through EOF with animation refused even
after image data, and bounded JPEG segments/scans through exact EOI. Dimensions
must be positive and <=32million pixels. This recognizes supported static container
structure; it is not codec/content authenticity proof. Real browser decode is a
separate cloud gate. Animated/video sticker entries may have a static thumbnail;
this operation never opens the main sticker file or starts animation/send/paid IO.

## Ordinary sticker admission (ADR0049, candidate71)

`listStickerChoices` has SEVEN required outer fields; `sendContext` is null unless
an optional `sendTarget:{thread,replyTo}` supplies a genuine existing destination
and optional original History reply (required nullable). Account-only callers keep
all existing behavior. Favorite, preview and send contexts are independent.

`enqueueSticker` and read-only `getStickerAdmission` take the identical strict
`{thread,stickerId,sendContext,requestKey,replyTo}`. A local requestKey is1..64 ASCII
alnum/_/-; replyTo is required nullable. Both return exactly
`{requestKey,status,sendId,messageId,errorCode}`. pending means an actual worker
owns unresolved admission (all nullable fields null); queued/sending/sent/refused
require a durable local32hex sendId. Only sent has an actual canonical positive
i32 messageId. queued/sending/sent have null errorCode. refused requires a committed
definite no-send classification. unknown has outcomeUnknown and no messageId;
nullable sendId distinguishes unproved admission from a known journal identity.
Missing evidence never means no-send. The query never admits or dispatches.

No History echo, generic Outbox/retry, automatic refresh/replay, draft clearing,
caption, upload, native client_id or total ordering with independent text/files.
Exact consumed/expired context lookup comes before fresh proof checks; changed
identity conflicts. One actual per-account send lane and the existing shared four
App jobs survive caller loss. Known queued receipt is returned early while that
SAME owned task retains its job/directory lifetime through true settlement.
Journal keys/terminal receipts remain until real account removal; no eviction.
Cold FULL recovery refuses queued and marks sending unknown, never dispatching.
The actual Host frame checks the original owner/destination/run/caps/self/TTL using
a private one-use permit. A confirmed native-ID result merges only through the
original-owned FULL transaction; late owner/target changes cannot create stubs.
All implementation/runtime evidence is pending the combined cloud gate.

Receipt negative ownership memory is bounded per account (maximum128), not per
terminal request. It retains no lease/document or native grant. Once such an
original owner is revoked, old same-Service contexts remain fenced. An opaque
service/account-incarnation/proof stamp allows a genuine new target read to bind
a fresh observation/stamp without healing any old context, even with equal SQL
birth. Parsing this context grants no permission. Foreign-Service contexts may
only perform exact hashed cold descriptive lookup. Completed keys remain only in the durable journal;
active attempt metadata remains bounded by the four actual jobs.

## Installed ordinary packs and historical sticker attempts (ADR0050/0051, candidate74)

`listInstalledStickerPacks({accountId})` returns exactly
`{accountId,items,coverage:'prefix',packContext:null|string}`. Each pack has exactly
`{packId,title,shortName,count,installed}` with literal labels, nullable shortName,
observed u64 decimal count or null when absent, and nullable observed installed.
Only ordinary sticker packs are supported. Validate the whole native vector before
returning a prefix of at most200; local Show more does not claim completeness.

`getStickerPackChoices({accountId,packId,packContext,sendTarget?})` returns exactly
`{accountId,pack,items,coverage:'prefix',actionContext:null,previewContext,sendContext}`.
The safe summary echoes the originally requested opaque packId while its other
fields reflect actual detail observations, including changed installation state.
Represented document/pack links must match the actual returned pack. Reissued
native pack tokens never become new App authority. Choice items keep their exact
five fields. Independent preview/send proofs have genuine internal Pack origin,
not Recent/Favorites membership; favorite controls remain unavailable. Absent
sendTarget yields null sendContext. Existing Recent/Favorites contracts stay exact.

Pack context registry is independent128/fixed5min/no live eviction and requires
original owner/run/caps/known self. Both reads use existing shared FOUR actual App
jobs and owned lifetimes, no account binding across native RPC. No IO or send occurs
just from either metadata read. All caption/text/reply/file/outbox state is preserved.

`listStickerSendReceipts({accountId,limit:32,cursor:null|string})` is a cached read
that supports offline/disabled accounts without Host/native calls. It returns
`{accountId,source:'cachedJournal',historicalOnly:true,items,nextCursor}`. Each item
has exactly `{sendId,thread,destinationTitle,status,messageId,errorCode,createdAt,updatedAt}`.
These are saved historical phases, never current-worker/permission assertions.
Destination title is nullable and requires the recorded incarnation still to match.
Rows expose no key/hash/raw target/History or native permission, and authorize no
resend or message navigation. Existing phase/null invariants apply; pending is not
a journal row. Dates are decimal local milliseconds.

Schema15 adds only the account index. Indexed rowid keyset paging fixes admission
membership/order at a first-snapshot high-water; each later page reads its own
current saved phases. Cursor registry128/fixed5min holds only original current
owner and metadata. It retains no MVCC/account lease across UI waits. Reads fetch
33 rows to emit32/real nextCursor, validate whole pages and raw target bounds, and
fail closed on original-owner loss, malformed rows or capacity. Empty cached history
never proves no earlier send. Source/runtime verification awaits the full cloud gate.


## Original-owned pack discovery and installation (ADR0052)

Two operations bring the candidate App surface from74 to76. Recent/Favorites
`listStickerChoices` now returns exactly eight fields: `accountId,source,items,
coverage,actionContext,previewContext,sendContext,choicePackContext`; all four
contexts are required nullable values. The five inner choice fields are unchanged.
`getStickerChoicePack({accountId,stickerId,choicePackContext,sendTarget?})` uses only
the original issued choice's privately observed pack association. It returns the
ordinary pack detail or null for an actually issued choice without a proved pack;
foreign choices fail. Null causes no native call and is not an empty pack result.
Incoming numeric message pack IDs are insufficient authority. `sendTarget` is the
same optional exact target used by `getStickerPackChoices`.

Both detail reads return exactly eight fields: `accountId,pack,items,coverage,
actionContext,previewContext,sendContext,managementContext`. `actionContext` stays
null; the other contexts are required nullable and independently purposed. A known
installed bool, known original self and manage capability are required to issue a
management context. Contexts are bounded128 per purpose, fixed five minutes, never
renewed past the original source expiry and never evict a live proof.

`setStickerPackInstalled({accountId,packId,managementContext,installed})` requires
all four fields, including an explicit bool, and returns null only for confirmed
target desired state. True installs; false uninstalls rather than archives. Explicit
Install confirmation must warn that Telegram may archive other older installed
packs; this view cannot list affected packs. No optimistic installed/favorite/cache
patch, automatic retry, auto-unarchive or automatic refresh occurs. Request a fresh
installed list/detail explicitly after the action. Ambiguous or lost writes remain
outcomeUnknown with retrySafe:false and consume the one-use context.

Shared four actual jobs and original owner/run/caps/self/storage/final binding
checks remain authoritative. Favorite/manage share one nonwaiting account guard;
durable send reciprocally excludes those actual writers before any proof consumption
or scope invalidation. Busy preserves proofs. Admitted favorite/manage invalidates
all old account public scopes, including installed/choice/preview/new-send proofs,
while keeping historical receipts, negative send-owner fences and composer drafts.
Caller loss/timeout retains the actual worker, directory lifetime and guard through
Host settlement and final checks. No SQL binding is held over native awaits.


## Explicit ordinary sticker-pack search (ADR0053)

`searchStickerPacks({accountId,query})` is the one additional read (candidate77).
Query is literal nonempty UTF8≤8192 bytes, never trimmed, normalized, persisted or
requested while typing. It returns exactly `{accountId,query,items,coverage:"prefix",
packContext}`: the existing five-field pack summaries, exact query echo and required
nullable context. Full native4096/192KiB validation precedes prefix200/final128KiB.
No total, continuation or exhaustive-search claim is made; installed false/null is
preserved and search observations are never inserted into the installed list.

Installed and search results share one max128 context registry/fixed five minutes,
with private original source/query/issued pack bindings. Unknown original self,
missing base pack-detail capability or capacity yields null context. An explicit
`getStickerPackChoices` on a genuine search context reuses detail8 and its independent
preview/optional target-bound send/management proofs, inheriting the source expiry.
A detail read never renews search authority or obtains fake Recent/Favorites origin.
Source/query switches invalidate UI selections; late A→B→A results cannot adopt.

The same actual four jobs, original owner/run/caps/self/scope, whole60s deadline,
real final storage binding and DirectoryLifetime remain held through actual work,
even after caller loss. No binding is held over the native RPC. Favorite/manage
admission revokes all old search proofs, so only an explicit fresh search can renew
observations. No file download, cache write or automatic detail/playback occurs.

ADR0054 adds exactly `openStickerClip({accountId,stickerId,clipContext})` for
explicit ordinary Video sticker playback. The required string clipContext is an
independent purpose proof: thumbnail, favorite, send, pack-read and management
contexts never authorize this read. Recent/Favorites choices and pack detail now
have exactly NINE required outer fields, adding required-nullable `clipContext`;
inner five-field choices, search and pack summaries are unchanged. Only actually
issued Video rows grant clip proof authority. Static and Animated/TGS rows do not.
The separate 128-entry registry has fixed five-minute source expiry without live
eviction; detail inherits the source expiry. Known original self, owner, run,
capabilities, source scope and exact issued row remain required.

The read invokes existing native `stickers.clip` once and keeps its private path
inside App. It uses shared four actual metadata jobs, the existing anchored
account cache FD, shared two viewer sessions and four actual viewer IO jobs,
without History rows or synthetic History leases. Full original controls and
source/deadline expiry survive file validation, installation and descriptor
adoption; lost callers cannot release actual work early. Every byte of the
bounded WebM container is walked before admission: at most 8 MiB, one VP9 video
track, no audio, nonzero dimensions at most 512 with one side 512, finite declared
and observed duration at most three seconds, finite element/depth budgets, and
no malformed or contradictory container. Unsupported codecs, lacing and unknown
structural encodings fail closed. No TGS or raster image is accepted as WebM.

Success returns the existing exact four-field CachedMediaDescriptor with
`kind:'video'`, `mime:'video/webm'`, canonical decimal `byteLength`, and opaque
`sessionId`. Its bytes use the existing generic native binary media command and
owned Blob resource; no new renderer path, HTTP URL or JSON binary body exists.
Once adopted, the existing idle/hard session lifetimes and Close/drain rules
apply, with original scope and lifecycle still required. This is explicit Video
playback only; it makes no claim of general animated/TGS support.

## Telegram GIFs and emoji

`listSavedGifs({accountId})` explicitly reads the saved GIF catalog for the
connected Telegram account. It returns `{context,gifs}` with up to 100 supported
MP4 rows of `{id,width,height,duration,mime}`. The context and row IDs are opaque.
The list can omit unsupported or oversized entries and has no pagination.

`openSavedGif({accountId,context,gifId,mode})` accepts an issued row from that
catalog. Choose `thumbnail` for a static preview up to 2 MiB or `clip` for MP4
playback up to 16 MiB. Both modes return the existing cached media descriptor.
The App holds the private cache file and uses the existing byte range and close
operations. Catalog replacement or connection loss revokes the original scope,
including an open viewer. `listSavedGifs` creates a viewing context.

`listThreadGifs({thread})` creates a saved GIF catalog for the observed
destination. `searchGifs({accountId,query,cursor,thread})` explicitly queries
Telegram's configured GIF provider, where `thread` is nullable for a viewing-only
catalog. It returns `{context,gifs,nextCursor}`. Both IDs and cursors are opaque.
Continue with the original query and destination. Each response replaces the
previous page, and the same preview operation opens its issued rows.

`sendGif({thread,context,gifId})` immediately sends an explicit selection to the
destination observed by the catalog. It consumes the context and reports
`{messageId}` after a matching Telegram acknowledgement is committed to history.
An uncertain result carries `outcomeUnknown` and `retrySafe:false`. There is no
automatic retry. Provider media that can be fetched through Telegram can be
previewed when it passes the supported container limits.

`listEmojiPacks({accountId})` returns the installed custom emoji packs as
`{context,packs}`. Each pack has `{id,title,count}`.
`openEmojiPack({accountId,context,packId})` returns `{context,pack,items}` for an
issued pack, with `{id,emoji,format,premium}` items. `openEmojiMedia({accountId,source})`
opens an issued pack item, an emoji appearing in the original visible message
selection, or an explicitly requested standard animated emoji. The corresponding
source kinds are `pack`, `message`, and `animated`. Media handles use the existing
guarded cached media routes. Statically decodable images, bounded VP9 WebM and
bounded shape-only TGS animations are supported. TGS is expanded to a private
bounded JSON file and played locally with an expression-free canvas renderer.

Sources: [Telegram GIFs](https://core.telegram.org/api/gifs),
[inline queries](https://core.telegram.org/api/bots/inline),
[custom emoji](https://core.telegram.org/api/custom-emoji), and
[animated emoji](https://core.telegram.org/api/animated-emojis).

## Original scheduled queue

`listScheduledMessages({thread})` explicitly reads the whole chat queue. `topicId`
is retained verbatim as the UI origin and does not filter native results. The exact
result is `{thread,items,coverage:'complete',actionContext:string|null}`. Each exact
row is `{scheduledId,scheduledAt:string|null,text:string|null,mediaKind:string|null,
unsupportedReason:'unsupportedMessage'|'unavailableTime'|null,canManage:boolean,canEdit:boolean}`.
Times are canonical positive decimal Unix milliseconds, divisible by 1000 and
within signed 32-bit seconds. The online-only sentinel is displayed read-only.
Texts are display data and must be escaped. These rows grant no History, file,
reply or sent-message authority. The whole response is at most 128 rows/128 KiB;
overflow, duplicate/foreign IDs and malformed native observations refuse rather
than truncate. Native `sent_at` is required; missing/invalid native time refuses
the whole list. Missing text remains null. `canManage` covers delete and send
now. Only `canEdit` grants text and time edits.

`editScheduledMessage({thread,selection,text:string|null,scheduleAt:string|null})`,
`deleteScheduledMessage({thread,selection})` and
`sendScheduledMessageNow({thread,selection})` return null only on confirmed native
success. Selection is exactly `{scheduledId,actionContext}`; both edit nullable
fields are required. Edits require an actual change and plain text of 1..4096
UTF-16 units. `scheduleAt` uses the same canonical decimal milliseconds, excludes
the online sentinel (2147483646 seconds), and must be at least 60 seconds ahead
at dispatch. Text-only edits pass the exact observed concrete date to native;
date-only edits preserve text, formatting and the original link preview. A text
replacement clears previous formatting and uses Telegram's automatic preview
policy. A returned preview must be attributable to a detected URL in the new text.
These operations do not accept caller-supplied entities or create queue entries.
All three mutations are writes in transport adapters: a lost response means
`outcomeUnknown`, never safe automatic replay.

Native `Message.ext.telegram.scheduled_manageable:true` and App's original
outgoing, self and time checks grant delete and send now for ordinary eligible
text and media. Native `scheduled_editable:true` additionally grants edit for
eligible text, including formatting and link previews. An older plain-text
observation can use its historical marker with the old plain-text checks.
Grouped, forwarded and special entries ineligible for these actions remain
visible. These markers attest raw Telegram facts unavailable in the frozen
generic Message DTO. Full
immutable native rows, original full self, account owner, run, capability instance,
thread and cached parent/topic identities bind the one-use view. Queue contexts
have an independent global cap of 128 and fixed five-minute lifetime; they are
never renewed, restored or evicted while live to admit another view. An explicit
list revokes all prior account contexts at admission, even if the replacement read
fails. One actual queue job per account and four shared metadata jobs exclude
overlap; actual jobs and blocking callbacks retain their slots and directory
lifetime after caller cancellation. Stop closes proofs and drains actual work.

The App consumes the view before native mutation. Native consumes its matching
original raw list snapshot and exact scheduled preflight rejects changed, foreign
or missing rows. No extra list replaces that snapshot during a write. Telegram
offers no compare-and-swap: another client can change the queue between preflight
and mutation. Success confirms the exact observable outcome, without claiming
server transaction isolation. Ambiguous/malformed/unconfirmed post-dispatch
results remain unknown. Queue disappearance is never send confirmation. A new
explicit list and selection authorizes a new deliberate action; it does not
resolve an earlier unknown. No durable command ledger, automatic retry, History
ingestion or outbox synthesis is used.


ADR0056 adds exactly one operation (CoreOperations 83), `setChatAutoDelete({thread,
sessionId,contextToken,seconds}) → null`, routed only to `chats.set_auto_delete`.
Seconds must be an exact integer from 0 through 2147483647; zero means off. Custom
values remain subject to server validation; no accepted preset list is promised.
The setter requires `chat.get`, `auto_delete`, and fresh `canSetAutoDelete`.

`refreshChatFlags` retains its existing fields and additionally always returns
`muted:boolean|null`, `muteUntil:string|null`, `muteState:"unknown"|"inherited"|"explicit"`,
`autoDeleteSeconds:number|null`, `canSetMute:boolean`, `canSetAutoDelete:boolean`.
Time fields are canonical signed decimal epoch-millisecond strings. These six
fields come only from the exact fresh response and its native
`ext.telegram.chat_settings` classification. Platforms without that metadata have
unknown/null settings and false controls, while their fresh existing flags remain
usable. Inherited mute is distinct from explicit unmute and does not clear or
confirm cached mute values. Mixed sound snapshots can remain readable with mute
writes disabled. Capabilities and fresh classification both gate controls.

The existing `setChatFlag` retains the exact request shape for `pinned`,
`markedUnread`, and `archived`; even null `muteUntil` is rejected for these flags.
For `flag:"muted"`, `value:true` requires a concrete finite future `muteUntil`
within the signed 32-bit Unix-second range, expressed as whole-second epoch
milliseconds. `value:false` permits an omitted/null end only. No forever or
reset-to-inherited write is exposed. Mute requires `chat.get`, `chat.flags`,
`chat.mute`, and fresh `canSetMute`.

Both setters consume the existing single-use 60-second context (64 contexts max),
bound to the exact account owner generation, plugin handshake/run/self identity,
persisted whole-chat row and fresh settings classification. A topic target is
invalid. One actual whole-chat action lock and bounded admission survive caller
loss until the real RPC and guarded ingest callbacks settle. Only an exact Empty
acknowledgement succeeds; native must have observed the requested value and
received acknowledged sparse ingest before returning it. Requested values never
update the local cache. Lost/malformed replies or stale lifecycle after dispatch
are outcome unknown, never retried automatically. Success requires explicit fresh
review for another proof; reopening or reconnecting supplies no confirmation.


ADR0057 adds exactly five operations (CoreOperations 88), with all request and
response fields required:

```ts
type FolderMember={memberId:string;title:string|null;pinned:boolean;excluded:boolean};
type FolderChoice={choiceId:string;title:string|null;kind:string};
type ManualFolder={folderId:string;title:string;canRename:boolean;canDelete:boolean;canSetChats:boolean;members:FolderMember[]};
type FolderManagementView={accountId:string;query:string;context:string|null;canCreate:boolean;manualFolders:ManualFolder[];choices:FolderChoice[];choicesTruncated:boolean};
readFolderManagement({accountId,query:string}):Promise<FolderManagementView>;
createChatFolder({accountId,context:string,title:string,chatChoiceIds:string[]}):Promise<null>;
renameChatFolder({accountId,folderId,context:string,title:string}):Promise<null>;
deleteChatFolder({accountId,folderId,context:string}):Promise<null>;
setChatFolderChats({accountId,folderId,context:string,addChoiceIds:string[],removeMemberIds:string[]}):Promise<null>;
```

This explicit fresh read calls `folders.list` once; cached folder contexts never
supply write authority. The four setters call only their corresponding frozen
native methods, under the same actual account lane as `refreshChatFolders` and
management reads. Admission of any native folder read/search invalidates older
management scopes before dispatch. Actual work, its global slot and account lane
survive caller cancellation until settlement; the deadline is 60 seconds.

Each original-owned immutable proof keeps the full fresh folder definitions,
handshake/capability identity, account run/self/storage owner, complete opaque
member maps and exact local row identity (row ID, creation time and kind) for
choices. The registry has 64 entries, a 60-second lifetime and no live eviction;
capacity exhaustion returns null context with all support gates false. A write
consumes its proof and account siblings before dispatch. No fallback to a new
owner, proof restoration or automatic replay exists.

Manual folders must be ordinary nonshared Telegram custom folders with canonical
int32 IDs at least 2 and no dynamic predicates. Members are the complete fresh
explicit include/pin union plus excluded-only references; unavailable cached peers
retain opaque identity and null title. Excluded-only references are read-only.
Choices are searched ordinary saved local rows from the same original account,
limited to 200 with truthful truncation. Choices never imply a complete roster.
The 256 KiB management bound includes actual opaque IDs; an oversized complete
roster refuses rather than dropping members. Selection IDs are per-proof opaque
identities, never transport IDs, display titles or replacement sets. Deltas are
unique/disjoint, at most 128 additions/removals each, and cannot remove the last
explicit member without additions. New titles are nonblank and at most 12 UTF-16
units; a title edit deliberately replaces native title formatting with plain text.

Full support requires a connected enabled nonreconnecting running account,
`folders` + `folders.matching`, negotiated major 1/minor at least 3 and the
operation capability (`folders.manage`, or `folders.edit` for deltas). Inventory
PluginSummary adds optional `negotiatedApi:{major:number;minor:number}|null`,
projected only from the actual running handshake, never the manifest. Missing or
null blocks only the new management UI. Support flags are proof eligibility,
subject to native view/config/server validation, not a reservation or guarantee.

A successful setter acknowledges native confirmation, leaves the cache untouched,
and supplies no new proof. Display requires explicit guarded `refreshChatFolders`.
Both transports treat all four setters as nonreplayable: lost/malformed replies,
timeouts or lifecycle loss after possible dispatch are `outcomeUnknown:true`,
`retrySafe:false`. A fresh view never resolves a previous unknown receipt.
Delete only removes the folder definition. There is no server CAS: another client
can race between preflight and upsert, including a concurrent create selecting the
same ID; readback detects some races but cannot guarantee isolated mutation or
collision-free creation. API 1.3/schema 15 remain unchanged.


ADR0058 adds exactly three operations (candidate CoreOperations 91), all result
and request fields required:

```ts
type GroupMetadataView={thread:Thread;context:string|null;title:string|null;about:string|null;
  kind:"basicGroup"|"supergroup"|"broadcast"|null;canEditTitle:boolean;canEditAbout:boolean};
readGroupMetadata({thread:Thread}):Promise<GroupMetadataView>;
setGroupTitle({thread:Thread,context:string,title:string}):Promise<null>;
setGroupAbout({thread:Thread,context:string,about:string}):Promise<null>;
```

Only whole existing group/channel rows from the same original account are eligible;
non-null topicId, local IDs and DM/self/bot profile rows refuse. The read calls
frozen `chats.get` and requires its exact fresh
`ext.telegram.group_metadata={kind,can_edit_title,can_edit_about}` plus BOTH
concrete title/about strings to describe known metadata. Missing/malformed
extensions or missing strings yield null title/about/kind/context and false gates.
Valid read-only metadata retains strings/kind with context=null. Empty about is
known empty; null is unknown. Cached labels never create metadata authority.

The new operations, `refreshChatFlags`, `setChatFlag` (including mute) and
`setChatAutoDelete` share the existing chat-flags four actual slots, one nonwaiting
account lane and whole-thread action lock. Admission revokes all older metadata, slow-mode, invite, permissions and member-invite
proofs for that account before native authority can be replaced. Existing flag
proofs retain their original own checks. Caller cancellation never releases
actual admission, storage binding or thread lock before settlement.

The combined metadata/slow-mode/invite/permissions/member-invite registry has at most 64 immutable one-use proofs, no live eviction,
and expires 60 seconds from ORIGINAL read start. Null context/false controls at
capacity preserves observations. Proofs capture original storage owner/plugin,
run, handshake/capability identity, full authenticated self and persisted row
ID/creation time/kind plus complete fresh title/about/kind/rights. Both setters
consume the issued proof/account siblings before dispatch, require original
connected enabled nonreconnecting running account, `chat.get` + `group.edit`,
and reject stale/replaced/no-op/unsupported fields. Original identity, persisted
row and deadline are checked around native calls and actual DB work.

Title inputs are exact nonblank strings of at most 128 UTF-16 units; about is an
exact string of 0..255 UTF-16 units (empty explicitly clears). No NUL, silent trim,
normalization or truncation is allowed. These are local supported bounds, not
Telegram maxima. Fresh strings are bounded to 32 KiB each, native envelopes to
1 MiB and the App result to 128 KiB; oversized observations grant no partial proof.

Each setter calls only its corresponding frozen `group.edit_title` or
`group.edit_about`, one field per refreshed explicit action. Native acknowledgement
includes exact readback; App requires Empty and does not ingest returned Updates,
upsert requested text or write the cache. An acknowledgement supplies no displayed
new value or replacement proof. Explicit fresh read is needed for another action.
Both transports classify setters as nonreplayable; malformed/lost possible-dispatch
results are `outcomeUnknown:true,retrySafe:false`. Unknown receipts persist across
fresh reads; no automatic retry, proof restoration or compensating write exists.
Native preflight/readback detect some races; no server CAS, isolation or rollback
is promised. Frozen API 1.3/schema 15 remain unchanged.


ADR0059 adds exactly two operations (candidate CoreOperations 93), with all
request and result fields required:

```ts
type GroupSlowModeView={thread:Thread;context:string|null;title:string|null;seconds:number|null;
  choices:number[];canSet:boolean};
readGroupSlowMode({thread:Thread}):Promise<GroupSlowModeView>;
setGroupSlowMode({thread:Thread,context:string,seconds:number}):Promise<null>;
```

Only an existing same-account ordinary supergroup or its whole forum parent is
supported; `topicId` must be null. The read uses one fresh frozen `chats.get`.
It requires the direct exact conversation and
`ext.telegram.group_slow_mode={kind:"supergroup",can_set:boolean}` plus a strict
nonnegative int32 interval. `seconds:null` means unknown/unavailable; `0` is known
Off. A known current interval outside the supported choices remains visible.
The literal fresh title describes the reviewed target; missing or oversized title
never falls back to cache and cannot issue a write context. Slow-mode authority
is independent of metadata title/about rights and does not require `group.edit`.

Choices are captured from the actual `group.slow_mode` capability object. For this
initial slice it must contain exactly the unique eight values
`[0,5,10,30,60,300,900,3600]`; advertised ordering is preserved. Missing, boolean-only
or malformed choices yield `choices:[]`, `context:null`, and `canSet:false`.
No platform preset list is synthesized. The setter accepts only exact integers
from 0 through 2147483647 that belong to those original captured choices, and
refuses a no-op. Both operations require original connected, enabled,
nonreconnecting account ownership, running plugin and `chat.get`; writes also
require `group.slow_mode` with that captured object and the fresh can-set predicate.

Slow-mode proofs are a distinct family sharing the combined six-family
64-entry capacity, with no live eviction, and the same original 60-second read-start TTL.
They bind the immutable exact thread, original storage owner/plugin/run,
capability identity/choices, handshake, full authenticated self and original
persisted row ID/created_at/kind plus known interval and literal target title.
Every admitted settings/metadata/slow-mode/invite/permissions/member-invite/member-ban read or write revokes all six group families
for that account before replacing native authority, including failed replacement
reads. The four actual slots, nonwaiting account lane, whole-thread lock and
storage binding remain held through real settlement after caller loss or shutdown.
At proof capacity a known read-only observation remains visible with no context.

The setter consumes its original context and calls only `group.set_slow_mode`,
without replacement reads, cache writes or local application of requested seconds.
Native success includes typed target acknowledgement and exact normalized readback;
App additionally requires Empty and original lifetime/row checks. Explicit fresh
read is required before another action. Native envelopes are bounded to 1 MiB,
fresh target titles to 32 KiB and App views to 128 KiB with at most eight choices.
Trusted definite refusals consume the proof. Malformed/lost possible-dispatch
results and original lifecycle loss are `outcomeUnknown:true,retrySafe:false`.
Both transports treat the setter as nonreplayable. Refresh never resolves or
retries earlier uncertain actions. Native preflight/readback detect some races;
server CAS, isolation and rollback are not promised. API 1.3/schema 15 remain unchanged.

## Existing permanent group invite link (ADR0060)

```ts
type GroupInviteLinkView={thread:Thread;context:string|null;title:string|null;
  kind:"basicGroup"|"supergroup"|"broadcast"|null;link:string|null;
  canReuse:boolean;canRotate:boolean};
readGroupInviteLink({thread:Thread}):Promise<GroupInviteLinkView>;
useGroupInviteLink({thread:Thread,context:string,revoke:boolean}):Promise<{link:string}>;
```

All fields are required; `topicId` must be null and `revoke` must be a literal
boolean. Read performs one direct `chats.get`, extracting only its fresh
`ext.telegram.group_invite_link={kind,link,can_reuse,can_rotate}` namespace and
same-response title. Missing/malformed observations return null fresh fields
and false controls. Missing or unusable permanent links remain unavailable:
creation is unsupported. Cached ext/title, usernames and guessed URLs provide
no authority. All `chats.get` readers discard this namespace before retaining
conversation data; reads/actions never upsert an invite URL into storage.

The supported native observation is the exact current authenticated-self-owned,
unrestricted permanent invite of a whole basic group, ordinary supergroup/forum
parent or broadcast, with fresh creator/invite_users rights and actual chat.get
and group.invite_link capabilities. Native owns exact peer/rights/invite/settings
preflight and typed replacement receipt plus Full confirmation. No topic,
migration following, other-admin enumeration, fallback export or creation occurs.

Both controls require one exact original context, validated link, fresh title
and kind. Invite, metadata, slow-mode and permissions contexts share a 64-proof bound without
live eviction; at capacity the fresh view is visible with context=null and false
controls. All read/settings/metadata/slow/invite/permissions admissions cross-invalidate the
account's group proofs, including failed replacement reads. The existing actual
four App slots, nonwaiting account lane, whole-thread lock, original storage
binding, persisted row identity, run/capabilities/handshake and full host self
observation remain held and rechecked through real settlement after caller loss.
The 60-second deadline starts at original read admission; actions inherit only
its remaining lifetime and never silently refresh authority.

`revoke:false` explicitly consumes the proof and asks native to confirm/reuse
that exact current link with zero Telegram mutations. `revoke:true` requests one
exact revoke/edit and a different confirmed permanent replacement. The action
returns only a strictly decoded required concrete `{link:string}`, never null,
an empty setter result, cached value or new context. Malformed/lost replies after
possible dispatch remain outcomeUnknown/retrySafe:false; no automatic replay,
compensation, outbox enqueue, optimistic cache update or event URL is produced.
Both transports classify this action as nonreplayable with its own object result
decoder, preserving the null-only decoders of other setters.

URLs are bearer secrets. The local accepted raw ASCII subset is exactly
`https://t.me/+HASH` or `https://t.me/joinchat/HASH`, with nonempty
`[A-Za-z0-9_-]+` hash and total length at most 2048 bytes. No normalization,
query/fragment/port/escape/Unicode or navigation validation is accepted. App
read/action envelopes are bounded at 128KiB. Plain selectable UI text expires
by the original read-start deadline and clears on refresh, switch, unmount or
identity loss. Returned links receive only the remaining original lifetime.
Safe receipts retain attempt/target/operation/phase/notice, never URLs, hashes or
proofs. No automatic clipboard, open, preview, fetch, send, logging, diagnostic,
cache, SQL, export or history persistence is permitted. Isolated fixtures use
nonfunctional synthetic links only. Full runtime verification remains required.

## Original-owned default group and sending permissions (ADR0061/ADR0062)

```ts
type BasePermissions={invite_users:boolean;pin_messages:boolean;change_info:boolean};
type SendingPermissions={send_plain:boolean;send_photos:boolean;send_videos:boolean;
  send_roundvideos:boolean;send_audios:boolean;send_voices:boolean;send_docs:boolean;
  send_sticker_group:boolean;embed_links:boolean;send_polls:boolean;send_reactions:boolean};
type GroupPermissions=BasePermissions & Partial<SendingPermissions>;
// Runtime maps are exactly K3 or exactly K14, never an arbitrary partial map.
type GroupPermissionsView={thread:Thread;context:string|null;title:string|null;
  kind:"basicGroup"|"supergroup"|null;permissions:GroupPermissions|null;
  keys:string[];writableKeys:string[];canSet:boolean};
readGroupPermissions({thread:Thread}):Promise<GroupPermissionsView>;
setGroupPermissions({thread:Thread,context:string,
  permissions:Partial<GroupPermissions>}):Promise<null>;
```

All eight view fields and all request fields are required; `topicId` must be null.
The patch contains one to fourteen literal boolean entries, restricted to the
original context's `writableKeys`, with omitted entries preserved. K3 contexts
permit only their three original keys. Empty maps, unknown keys, aliases, nulls, numeric truthiness and extra request properties
are refused. True means ordinary members are allowed that default action;
false means the default restricts it. This map does not describe effective
permissions, admin privileges or member exceptions.

Recognized profiles are exactly K3=`[invite_users,pin_messages,change_info]` or
K14=`[invite_users,pin_messages,change_info,send_plain,send_photos,send_videos,
send_roundvideos,send_audios,send_voices,send_docs,send_sticker_group,embed_links,
send_polls,send_reactions]`. The captured capability may order those keys
differently; `keys` preserves that actual order. Boolean, missing, duplicate,
partial, extra or malformed capabilities return `keys:[]` and no fresh
permissions projection or context.

Read performs one direct frozen `chats.get`, using its exact fresh
`ext.telegram.group_permissions` namespace, boolean `Conversation.permissions`
map and same-response title. K3 requires exactly `{kind,can_set}` and a K3 map;
App derives writable keys in capability order when `can_set=true`. K14 requires
exactly `{kind,can_set,writable_keys}` and either a complete K14 modern map or
exactly K3 for an unsupported sending form. Native `writable_keys` must equal
the actual capability order filtered to the projected map, or be empty;
`can_set` must equal whether that list is nonempty. A K14 map with only K3
writable keys, partial sending map, reordered/duplicate list or old namespace
under K14 is invalid; there is no malformed-profile downgrade fallback.

App issues context only for a valid observation, nonempty eligible list,
concrete title and available shared proof capacity. `writableKeys` contains only
keys authorized by that issued original context; without context it is always
empty and `canSet=false`. Known read-only map/title/kind remain visible. Missing
or malformed observations remain null, without borrowing cached fields. Native
method availability and original connected running ownership are also required.
`group.edit`, invite and slow-mode capabilities grant no permissions authority.
Transient invite namespaces are discarded before decoding every `chats.get`.

Modern sending requires unset legacy aggregate bans, equal sticker/GIF/game/
inline bans and allowed link previews only with allowed text. Unsupported forms
retain exactly K3 values and eligibility without normalizing any sending flag.
`send_sticker_group` changes all four named actions together; raw `send_stickers`,
`send_gifs`, `send_games`, `send_inline`, `send_messages`, `send_media` and aliases
are refused. Media types and reactions are independent. For a modern context,
App validates the resulting text/link dependency against the original map before
dispatch: restricting text with previews allowed needs explicit
`embed_links:false`; allowing previews with text restricted needs explicit
`send_plain:true`. No key is inserted automatically. These are whole-group
defaults; link previews do not govern typing or opening URLs, and reactions do
not configure the allowed-reaction list.

Only whole ordinary basic groups and ordinary supergroups/forum parents are
supported. Native additionally requires exact complete peer/default-rights
observations and current creator or all four ban_users/invite_users/pin_messages/
change_info admin bits. Public or linked supergroups and missing lossless wire
mask evidence remain read-only. Missing/nonzero-date defaults, unsupported peer
classifications, topics, migrations and foreign scope grant no write proof.

Metadata, slow-mode, invite and permissions proofs share at most 64 entries,
without live eviction. At capacity, known values remain visible with null
context, empty `writableKeys` and false controls. Every admitted shared settings
read/write revokes all account sibling group proofs, including failed replacement reads. The
setter consumes only its exact original permissions proof before native work
and never refreshes it implicitly. Original storage/row identity, account,
plugin/run/capability identity, values and exact key order, original projected
map and writable list, handshake and full host self remain
checked around awaits and owned DB operations. The existing actual four slots,
nonwaiting account lane, whole-thread lock and storage binding remain held until
real settlement after caller loss or shutdown. TTL is 60 seconds from original
read admission; actions inherit the remaining original deadline.

Native makes one whole-rights mutation, changing only explicitly submitted
mapped inverse bits and preserving every unexposed original flag and zero date. Equal patches still
require that same one-request contract. Native requires a strict rich target
rights acknowledgement and a new exact Full readback, both with received raw
mask evidence; App accepts only literal native `{}` and returns literal null.
A rich object, native null, truthy value or malformed/lost possible-dispatch
result is outcomeUnknown:true/retrySafe:false. Trusted definite refusals consume
the proof. Both transports use a null-only nonreplayable setter decoder; invite
retains its separate object decoder. No requested map, cache/DB/event update,
replay, new context or optimistic success is produced. Another explicit read is
required after confirmed success; a later equal read cannot resolve an earlier
unknown attempt. Server CAS, isolation, lost-update protection and rollback are
not promised. API 1.3/schema 15 remain unchanged.


## Original-owned one-person group invitation (ADR0063)

```ts
type GroupInviteCandidate={userId:string;label:string;username:string|null};
type GroupInviteChoices={thread:Thread;choiceContext:string|null;items:GroupInviteCandidate[]};
type GroupMemberInviteView={thread:Thread;userId:string;context:string|null;
  title:string|null;userLabel:string|null;kind:"basicGroup"|"supergroup"|null;
  eligibility:"eligible"|"already_member"|"unavailable";canInvite:boolean};
readGroupInviteChoices({thread:Thread}):Promise<GroupInviteChoices>;
readGroupMemberInvite({thread:Thread,choiceContext:string,userId:string}):Promise<GroupMemberInviteView>;
inviteGroupMember({thread:Thread,context:string,userId:string}):Promise<{added:boolean}>;
```

All fields are required, including explicit nullable values; only whole groups
with `topicId:null` are supported. These operations require the actual API1.4+
major1 handshake and literal enabled `contacts.list`, `members`, `members.invite`
and `members.invite.preview` capabilities. There is no API1.3 fallback.

Choices call only `contacts.list` for the original account. The complete result
must have at most256 contacts, at most1MiB and no continuing cursor. App projects
only canonical positive user IDs, concrete safe labels and optional literal
usernames, requiring known `is_contact:true`, `is_bot:false`, `is_deleted:false`.
Self, unknown flags and malformed name rows are excluded; malformed/local/duplicate
IDs or over-bound/incomplete input refuse the entire result. Phones, presence, bio,
ext and ID-as-label fallbacks never enter choices. The App result is at most128KiB.

The immutable one-use choiceContext binds the original account/storage/run,
authenticated self, capabilities and persisted destination row to the exact
candidate set. Preview consumes that context and admits only one listed ID for
the exact original whole thread. It calls only the API1.4 pure
`members.preview_invite({account_id,chat_id,user_id})` seam and validates all
required exact fields, matching pair IDs, concrete safe fresh labels/kind and a
literal eligible boolean before issuing a separate pair context. Already-member
and unavailable observations issue no authority. A fresh label is returned for
explicit review; it never replaces the label of an existing review.

Choices and pair contexts share the fifth group family and the combined64
registry with metadata, slow mode, invite links, permissions and member bans. No live proof
is evicted. At capacity, safe read-only observations survive with null context
and false `canInvite`. Every admitted shared reader/writer invalidates all six
families before replacement, including failed reads and candidate/preview reads.
Both context lifetimes start at their own original read admission and last at
most60s; preview requires the choice still live at admission. Invitation is
clamped to the original pair deadline. There is no context renewal/read fallback.

All three operations use the existing four actual settings slots, nonwaiting
account lane and whole-thread lock. Original row ID/created_at/kind, account
storage, run, capability identity, handshake and full authenticated self are
checked around native calls and DB work. Caller loss prevents undispatched work;
actual jobs retain their slot/lane/thread/storage binding through real settlement
and shutdown drain. No second member pool exists.

Invitation consumes the exact selected pair proof and siblings, then sends only
`members.invite({account_id,chat_id,user_ids:[selectedId]})` once. The result must
be exactly `{failed:[]}` or `{failed:[selectedId]}` with no extras. App returns
exactly `{added:true}` or `{added:false}` after final original lifetime/row checks.
`added:false` is a refused attempt requiring a fresh explicit review. Malformed,
missing, foreign, multiple or lost possible-dispatch results, identity loss or
failed final checks return `outcomeUnknown:true,retrySafe:false`. No optimistic
DB/cache/event/contact updates, automatic replay or member-list refresh occurs.
Both transports must decode this dedicated strict object and treat
`inviteGroupMember` as nonreplayable, retaining their separate null-only setters
and invite-link object decoder.


## Original-owned ordinary-member permanent ban (ADR0064)

ADR0064 adds exactly two operations (candidate CoreOperations 102). All request
and result fields are required, including explicit nullable values:

```ts
type GroupMemberBanView={thread:Thread;userId:string;context:string|null;
  title:string|null;userLabel:string|null;kind:"supergroup"|null;
  state:"member"|"permanently_banned"|"unavailable";canSet:boolean};
readGroupMemberBan({thread:Thread,userId:string}):Promise<GroupMemberBanView>;
setGroupMemberBan({thread:Thread,context:string,userId:string,banned:boolean}):Promise<null>;
```

Only an existing whole private unlinked ordinary supergroup or forum parent is
supported, with `topicId:null` and one canonical positive selected user ID.
The original connected, enabled, nonreconnecting running account/plugin must
have actual major1 API1.5+ and literal boolean `members`, `members.ban` and
`members.ban.preview` capabilities. Both native methods must be registered.
Older or malformed negotiation refuses without another read or mutation fallback.
This pair-only flow does not require `chat.get`; existing metadata and settings
flows retain their `chat.get` requirement.

Read calls only the pure `members.preview_ban({account_id,chat_id,user_id})`.
App validates the exact seven native fields, required nullable field presence,
matching pair, strict state/kind/boolean and safe fresh labels within128KiB.
Unsupported, restricted, finite or noncanonical bans remain unavailable; no
expiry or absence is inferred. Safe member/permanently-banned observations can
remain read-only. Missing capacity retains those observations and labels with
`context:null,canSet:false`. Malformed or foreign reads are errors.

An opaque one-use context binds the exact user, original state, whole thread,
storage owner, persisted row ID/created_at/kind, authenticated self, run,
handshake and original capabilities. Only member permits `banned:true`; only
permanently_banned permits `banned:false`. Contexts use the same combined64
six-family group registry, including invitation choices, with no live eviction.
Every admitted settings/group reader or writer invalidates all six families
for that account before replacement, including failed reads and both preview
families. The separate chat-flag proof budget stays independent.

The original read-admission60s expiry is retained; the setter deadline is clamped
to it. Both operations use the existing four actual settings slots, nonwaiting
account lane, thread lock and original storage binding. Caller loss prevents
undispatched work while actual work retains every guard through settlement and
shutdown drain. Original lifetime/row checks surround native calls and DB work.

Set consumes the selected proof and siblings, then sends exactly one frozen
`members.ban({account_id,chat_id,user_id,banned})`, omitting `until`. Permanent
means no scheduled expiry. Unban removes only the ban and does not add the person
back. Native confirms its rich transition ACK and genuine targeted readback;
App accepts only literal `{}` and returns literal `null` after final checks.
Missing, null, boolean, rich or lost possible-dispatch results, identity loss
or failed final checks produce `outcomeUnknown:true,retrySafe:false`. Definite
refusals consume authority. No DB/cache/event/contact updates, synthetic success,
automatic refresh, replay, invitation or compensation occur. Both transports
mark this setter nonreplayable and require its literal null result, preserving
the invitation and invite-link object decoders. Database schema remains15.

## Original group photo selection, upload and replacement (ADR0068)

The existing six-field photo read DTO and omitted-path removal remain unchanged.
The upload surface adds these seven closed operations. Every listed field is
required, including literal null metadata and `thread.topicId:null`:

```ts
type PhotoSelection={selection:string;thread:Thread;state:
  "choosing"|"copying"|"ready"|"cancelled"|"failed"|"claimed"|"consumed";
  name:string|null;size:number|null;width:number|null;height:number|null;
  error:string|null};
startGroupPhotoSelection({thread:Thread,requestKey:string}):Promise<PhotoSelection>;
getGroupPhotoSelection({thread:Thread,requestKey:string}):Promise<PhotoSelection|null>;
cancelGroupPhotoSelection({thread:Thread,selection:string}):Promise<PhotoSelection>;
discardGroupPhotoSelection({thread:Thread,selection:string}):Promise<PhotoSelection>;
readGroupPhotoSelection({thread:Thread,selection:string,offset:number,length:number}):
  Promise<{selection:string;offset:number;total:number;bytesBase64:string;eof:boolean}>;
previewGroupPhotoUpload({thread:Thread,selection:string}):Promise<{
  thread:Thread;selection:string;context:string;title:string;kind:"supergroup";
  current:"present"|"absent";operation:"replace"|"set";name:string;
  size:number;width:number;height:number}>;
uploadGroupPhoto({thread:Thread,selection:string,context:string}):Promise<null>;
```

Selection and App context are independent random128-bit lowercase32hex tokens.
The receipt-first request key is bounded to128 safe ASCII bytes. Repeating it
reads its original current-session receipt; it never reopens a chooser. Only an
explicit Choose image starts the existing singleton chooser. Recovery and
cancellation stay bound to the original thread, receipt and phase. A reconstructed
or foreign session cannot create positive selection authority.

The initial subset is static opaque square RGB8 PNG, 160..1024 pixels per side,
1..1048576 bytes. Names are original sanitized nonblank UTF-8 basenames<=255bytes;
errors are static ASCII machine codes<=64bytes. Unknown error codes display a
generic failure. Ready/claimed/consumed carry full valid image metadata. The
selection result is<=64KiB and preview<=128KiB. No path, digest, native source
context or byte payload is part of these DTOs, except the dedicated display read.

Display reads are strict integral ranges: length1..65536, offset>=0,
offset+length<=the original size, total1..1048576. The result must echo the exact
selection and offset, canonical padded standard base64 of exactly `length` bytes,
and exact EOF. The result is<=128KiB. The renderer assembles at most1MiB and fully
decodes the original local Blob before enabling Review; no crop, browser
reencoding, remote image or path reopening is involved. Closing or changing the
image revokes its object URL. Harmless retained local drafts can be decoded again
on remount without reading a source or renewing a preview automatically.

Upload controls require genuine methods from one adapter wrapper bundle,
negotiated major1/minor>=8, the existing literal `chat.get`/`group.photo` gates,
and exactly this closed upload capability value:

```json
{"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576}
```

Core/App still authoritatively verify the original actual Host/plugin handshake,
source ownership and method admission. API1.7 peers retain supported removal and
read-only observations. Choosing only stages/displays an image. Separate Review
performs the pure original preview, then a Cancel-first immutable named modal
submits exactly Set photo or Replace current photo. Telegram may process the
image. Source, owner, support, capacity or original deadline changes revoke the
review; no refresh, chooser, preview or mutation is automatic.

The upload deadline is fixed600000ms from original preview admission before any
bridge await. It never renews at display, review, submit or progress; removal
keeps its original60000ms. Photo upload and removal use the same ninth family and
combined64 safe receipt history. Pending/unknown receipts retain original labels
through panel remount, navigation, reconnect and caller loss and are never
evicted or retried. A separate deliberate new-action acknowledgement and fresh
preview are required after unknown. Selected private copies share the existing
retained16 limit with file attachments; completed upload copies remain retained.

Both transports require literal `null` upload success. Malformed/missing/lost
possible-dispatch results are unknown and nonretryable. A genuine correlated App
error may additionally expose only this normalized closed detail, with outer
`retrySafe:false` and no `outcomeUnknown:true`:

```ts
groupPhotoUpload:{version:1;phase:"before_remote"|"upload_only";
  finalDispatched:false;retrySafe:false}
```

Only exact validated detail can grant a pre-final notice; upload_only warns that
temporary uploaded bytes may remain. Missing, invalid or contradictory detail
grants no pre-final certainty. Existing genuine definite final denials remain
refusals; possible-dispatch errors stay unknown. Neither outcome grants source
release, replay, proof renewal or a composer/outbox operation. This source
contract does not promote verified counts or claim runtime acceptance.
