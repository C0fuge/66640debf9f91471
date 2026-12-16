# MAX connector

This is an **offline-testable foundation, not a complete API 1.0 plugin or MAX
parity implementation**. In particular, required `messages.fetch_recent` supports
only the first server page; its continuation fails explicitly. Do not ship this
as a fully conformant messenger plugin until that limitation is resolved.

## Install and test

From this directory, prepare the interpreter before plugin discovery:

```sh
uv sync --locked
uv run --locked pytest
```

The manifest invokes the prepared `.venv/bin/python`; the host does not install
packages. Runtime dependency is exactly `maxapi-python==2.5.0`, resolved with all
transitive artifacts in `uv.lock`. MIT license and the upstream copyright notice
are included in `THIRD_PARTY_LICENSES.txt`. The SDK is the repository path
`../../sdk/python`. The private file locking currently requires POSIX.

Tests use synthetic temporary directories, the actual pinned models/payloads,
injected adapters/transport, and the SDK's schema-checked FakeCore. They do not
connect, authenticate to MAX, discover environment tokens, access a keyring, or
import the legacy backend. The wire injection entry point is test-only; the
production entry point always uses `PyMaxAdapter`.

Local quiet-night validation initially performed source AST parsing, JSON parsing,
`git diff --check`, and `uv lock`. Dependencies/test tools were not installed on the
host; pytest execution belongs to CI. No real-server behavior has been verified.

## Implemented and deliberately bounded

| Area | Behavior | Remaining limitation |
|---|---|---|
| SDK lifecycle | Fast account acceptance, ordered initial status, responsive ping, bounded cleanup on stop/shutdown/EOF; saved-session reconnect with exponential backoff capped at 60 seconds | No server/network authentication exercised |
| Account isolation | Explicit per-account `state_dir`, account owner binding, exclusive lifetime lock, separate device and instance IDs | POSIX file locking; no legacy data import |
| Session storage | Custom PyMax `StoreProtocol`; atomic private JSON, directory 0700/files 0600, durable fsync, no symlink/hardlink session reads | Session tokens are stored unencrypted in the private directory, like the upstream SQLite session |
| Device identity | Persist device ID, instance ID, selected phone/QR transport and generated user agent before connection; preserve session sync markers and rotated token | No device/transport migration UI |
| Auth | Generic SDK phone, code, optional server-requested password challenge (three attempts), QR link/expiry/poll/confirmation; cancel/restart and rejected-input steps; no console providers | Existing accounts only; no registration, logout/settings for 2FA, email recovery or imported sessions |
| Initial data | Emit login contacts/chats/messages and additional validated chat pages seeded by a present LOGIN `chatMarker`; buffer live events until discovery finishes | Absent login marker remains unknown/partial; no `conversations.synced` deletion/reconciliation signal or claim of exhaustive membership |
| Live data | New/edited message upserts, chat updates, scoped message deletions | No durable event replay, presence projection or gap closing |
| Text send | One literal-text request using pinned payload models; basic same-chat reply; confirm only the returned outgoing platform message; emit the confirmed upsert | Only absent/empty entities are accepted; the advertised entity-type list is empty. Formatting, silent/topic/comment/effect sends are unsupported |
| Local send journal | A supplied `client_id` binds to the exact chat/text/reply payload. Confirmed retries return and re-emit the stored message. Authoritative results/upserts preserve the exact ID in `ext.max.client_id`, including an empty ID. Pending/unknown retries fail without sending again, across restart | Does **not** claim server deduplication or exactly-once delivery. No `client_id` means no durable local replay protection. Journal is capped at 10,000 entries; every private state file has a 64 MiB limit. New keyed sends are refused when full |
| Service messages | Pinned `CONTROL` and `CALL` attachments project to timeline actions. Exact group-creation and title-change events preserve their bounded titles, and call events preserve the reported participants, duration and state | Other control events are displayed generically. Optional missing metadata stays absent |
| Scheduled text | One original delayed text or plain same-chat reply. Success requires the original MAX response to confirm the selected fire time | Choose a whole-second time at least one minute ahead. Scheduled media, listing, editing, cancellation, and sending now are unavailable |
| Delete | Fresh chat-scoped message preflight, one delete request, exact chat/ID acknowledgment, then scoped `messages.deleted` and `{}` success. `revoke=false` supports incoming messages; `revoke=true` requires outgoing sender identity | At most 100 input IDs, duplicates normalized; regular `USER` messages only. Comments, scheduled/service messages, admin deletion of others' messages and automatic replay are unsupported. Server permissions still apply |
| Edit | Fresh single-message and single-chat preflight; literal plain text; one request with unchanged attachments omitted; required exact returned edited message | Saved Messages and explicitly writable ordinary member groups only. Observed per-run server timeout, strict message age and no-edit flags are required; no media/formatting/links, channels, other DMs, scheduled/comments/service messages or replay |
| Profiles | Fresh single-user `CONTACT_INFO` read for `profile.get` and `contacts.info`; exact current owner/runtime and original `ONEME` names | No cached login/custom-name fallback, avatar path, inferred username/status/birthday, or photo/username mutation |
| File delivery | Send one JPEG/PNG photo, supported MP4 video or document with an optional literal caption. On API 1.18, send two to ten photos or supported MP4 videos as one album with one caption. Download individual album items or a single photo/video/voice/document into the account cache. Read fresh user/chat avatars and the latest profile photo | Album download requires all items to be photos or ordinary videos. Voice/video-note uploads, unsafe files and external/HLS-only playback remain unavailable |
| Message actions | One native forward with attribution, standard emoji reactions, scoped pin/unpin and ordinary polls | The app supports one reviewed forward within the original account, reactions, pin/unpin, anonymous single-choice poll creation, voting and closing. Pin lists return one bounded page and claim completion only at a stable observed count. Poll quizzes and batch forwarding remain unavailable |
| Group operations | Exact chat reads, account-scoped member pagination, title/about and supported permission flags, ordinary create/join/leave and private invite link reads/rotation | The App supports metadata/permission edits, member lists, reviewed invite link use/rotation, reviewed private-link join, reviewed non-destructive leave, and reviewed creation with one saved contact |
| Folders | Read native custom folder order, show observed dynamic membership, edit ordinary MAX rules, and manage manual folders through the App | Dynamic membership uses cached evidence. Organization filters and native built-ins remain unsupported |
| Chat notifications | Review the observed group/channel notification setting and apply timed mute or explicit unmute through the chat settings panel | Requires the exact server setting in this run. Other chat flags and chats without a reported setting remain unavailable |
| Account operations | Fresh phone lookup, contact membership and custom names, reviewed original profile name and bio, observed privacy settings and scoped read receipts | Reviewed profile editing requires API 1.17 and a complete native own-account observation. Username and profile photo edits remain unavailable |
| Recent history | Request a newest page, validate its raw bounded envelope, deduplicate IDs and sort by timestamp/numeric ID descending; bounded limit 1–200 and four actual native tasks per Runtime, with configured caller timeout | Continuation is unsupported; even short/empty pages cannot falsely close history. Caller cancellation/timeout and stop cancel native work; a cancellation-ignoring task retains admission until it actually finishes |

See `MaxPlugin.capabilities` for the declared contracts and parameter bounds.
`chat.sync`, `contacts.list`, `history.fill_gap`, `history.jump_to_date` and
shared-media search remain absent. The global ghost preference still allows MAX
accounts to connect. Core suppresses outgoing read receipts and typing. MAX
controls its reported online status.

## Reviewed leave

On API 1.17 or newer, MAX declares the distinct `chat.leave` review profile 2
for ordinary groups and broadcast channels. `chats.get` takes a fresh native
membership observation and issues a single-use token under `ext.max.chat_leave`
for the original connected account, chat and read ID. The next account operation
invalidates the review. Before sending `CHAT_LEAVE`, the plugin reads the same
chat again and checks the account's role, membership, title and leave rights.
It confirms departure only after the native response and another same-chat read
report `LEFT` or `REMOVED` with that account absent. Owners and unsupported chat
kinds receive no review. If the result after dispatch is uncertain, the request
is not replayed. Contact Hub keeps local history and files.

API 1.17 also supports reviewed MAX invitation links in the form
`https://max.ru/join/<token>`. MAX reads the target with `LINK_INFO` and checks
the same native chat again before sending a single `CHAT_JOIN`. An acknowledged
approval request stays in the activity panel without opening a chat or recording
membership. If MAX acknowledges direct membership, Contact Hub reads the same
chat and confirms the acting account is a member before inserting and opening
the new local chat. An independently discovered chat stays independently owned.

`request_timeout` is a validated integer (5–60 seconds). Optional `proxy` is typed
and marked `x-secret`; no credentials are accepted through environment discovery.
The library's raw logger is suppressed independently of the core log level,
because upstream debug frames can contain tokens and message text. Errors exposed
to the core are fixed descriptions, with no raw API exception payloads. Stdout is
reserved for SDK JSON-RPC frames.

## Bounded chat discovery

The pinned public `on_raw` hook observes LOGIN response metadata that `App.start`
does not expose through `client.chats`. A present integer `chatMarker` seeds
command-53 requests. The adapter follows each exact returned marker, with a
cancellable two-second pause before each request. Explicit zero makes no request;
absent LOGIN marker remains unknown and preserves the original partial upserts.
Present null/string/bool/float markers, missing/invalid page fields, invalid chat
models, repeated/cyclic cursors, or budget exhaustion fail startup. Markers have
no invented monotonic direction. Budgets are 128 pages, 10,000 received chat rows
(including login and duplicates), and 300 seconds; these are local safety limits.
No partially drained result is published as a successful discovery. A fatal live
event-buffer overflow cancels pending discovery, and account stop owns its tasks.

This behavior is grounded in the actual request/ack schema and page-drain call
sites of the [public MAX web bundle](https://web.max.ru/_app/immutable/chunks/D0OzoqHp.js)
captured 2026-11-25 Moscow, SHA-256
`3d300974d8508a3674a5f56e4be618249fb4dea8661044398fbc96f91b32a181`.
Only original adapter logic is included. A terminal marker proves that this page
chain ended; it does not establish deletion-authoritative full snapshot semantics.
No `chat.sync` capability or `conversations.synced` event is added. Required
message-history continuation remains explicitly unsupported.

## Send uncertainty

Before a keyed send, a durable `unknown` record is written. Once a platform message
confirms success, the record becomes `confirmed`. A network failure, cancellation,
malformed response, process death, or a crash between the response and journal
commit leaves uncertainty. It must be reconciled manually; it is never retried as
a known-safe send. Error replies use `NETWORK` with `outcome: "unknown"` and
`retry_safe: false`, never the safe pre-send `UNAVAILABLE` code.

Basic reply acknowledgments must contain the observed REPLY link with the exact
source message and parent chat; missing, foreign or contradictory metadata stays
unknown. This check runs before correlation/journal confirmation and before reusing
an older confirmed journal receipt. An old receipt without the observed relation
never permits another send or a plain-text fallback.

The upstream `send_message` generates its own `cid` and parses Markdown. The adapter
instead uses `SendMessagePayload`/`SendMessagePayloadMessage` with empty elements,
then the same `App.invoke(MSG_SEND)` and response model path. This preserves literal
text and sends once. A persisted monotonic `cid` preserves per-device sequence
continuity; it is correlation metadata, **not proof of server idempotency**.

## Confirmed deletion and editing boundary

Deletion first sends pinned `GetMessagesPayload` through `App.invoke(MSG_GET)`.
Every selected ID must be present exactly once, in the requested chat context,
with a sender, regular message type and no scheduled/comment identity. Explicit
envelope/message chat contradictions are rejected. An absent message `chatId`
uses its request parent, as the pinned library does. For everyone, sender must
match this account's authenticated self; for me, incoming messages are allowed.
The account connection generation is checked again before the mutation. A failed
preflight is a safe pre-dispatch failure; it does not report an uncertain write.

`DeleteMessagePayload` sends `forMe = !revoke`. The pinned convenience method
discards its response and unconditionally returns true, so it is not used.
The actual first-party web command-66 binding instead requires acknowledgment
`chatId` and `messageIds`, with optional comment `postId`. Its deletion caller
maps `forAll` to inverse `forMe`, uses only returned IDs and rolls back missing
ones. This adapter requires the exact whole selected ID set after normalizing
duplicate/order differences, the same chat, and no comment field. Partial/empty,
foreign, malformed or lost acknowledgments never become `{}` success or a
fabricated full deletion event. Independent live notifications can still arrive.

Exactly one mutation request is made; batches are never split or automatically
retried. Cancellation after dispatch and any uncertain response use `NETWORK`,
`outcome: "unknown"`, `retry_safe: false`. The frozen delete method has no request
key; no durable replay/idempotency guarantee is added. A later explicit repeat
must pass a fresh preflight and may return not-found. This is not a promise that
the entire batch was unchanged when the result is unknown.

These response and flag semantics come from the same hashed first-party bundle
linked above: command schemas/bindings at decoded-character offsets 205230 and
216323, actual deletion loop at 784470. Request models and the lossy wrapper are
in the pinned `api/messages/payloads.py` and `api/messages/service.py`. All adapter
logic is original; no minified source was copied. Live server behavior remains
unverified.

Text editing is deliberately narrower than the full MAX client. Raw LOGIN/LOGIN2
configuration and notification134 retain an explicit validated server
`edit-timeout` for the current adapter run. Missing or invalid policy denies edits;
close/reconnect revokes it. Full server-map replacement and notification patches
have separate semantics. An edit proof records the policy generation; an updated
policy invalidates it before dispatch. The clock is local wall time, matching the
first-party client's Date.now(), with no inferred server-clock offset from login
sync timestamps. Expired and future-dated messages cannot authorize a write.

Fresh MSG_GET and CHAT_INFO reads target exactly one requested message/chat,
bypassing the library's cached get_chat helper. Only authenticated outgoing plain
USER text with no old formatting, attachment, link, scheduling or comment fields
is accepted; no-edit bit32 denies it. Fresh DIALOG/ID0 establishes Saved Messages.
An ordinary CHAT additionally needs explicit active membership and input
restriction64 clear. Other DMs/bots and channels are unsupported in this slice.

The pinned EditMessagePayload is used for one command67, literal text and empty
elements. Its default attachments field is removed so unchanged media is never
replaced by a hidden default. The convenience edit helper is bypassed: it parses
Markdown, prepares uploads and retries an attachment error. Pinned App.invoke and
ConnectionManager.request perform one transport send; no wrapper retry is used.
The response must confirm the exact message/chat, authenticated sender, original
creation time, requested text and edited status. Preflight/config/clock failures
are definite. Once the invoke coroutine is entered, cancellation, stale run,
malformed/foreign/partial/lost responses are NETWORK with unknown outcome and
retry_safe:false. A successful reply is a required MessageResult, not a local
requested-value write. Independent live edit notifications may still arrive.

The same first-party bundle establishes this bounded policy: decoded-character
offsets313868 (clock),508368 (timeout),588902/592530 (message flags/policy),
655266/659765/671937 (group input/member rights),666395 (Saved Messages),
518400/767112/862494 (config merge/notification dispatch), and852450–853350
(ordinary edit request/returned message). No fixed edit window or rights fallback
is invented. Real server acceptance is unverified.

## History safety and contract gap

The pinned `ChatHistoryPayload` has `from` as a timestamp and unconstrained integer
`backward`/`forward`. `fetch_history` returns message models only. Neither it nor the
upstream tests establish an authoritative maximum page size, inclusive/exclusive
same-millisecond boundary, or server continuation/exhaustion marker. Opcode names
and a short page are not evidence of completeness.

The first page always returns an opaque, versioned account/chat-scoped cursor.
Using that cursor produces `NOT_SUPPORTED` before another server request or any
history mutation. Repeated calls and restarts fail in the same way. A cursor from
another account/chat produces `INVALID_PARAMS`. No cache grows with requests.
This is intentionally partial required-method coverage, not pagination support.

The Contact Hub timeline can load older MAX messages over `history.sample_before`.
It saves validated new rows in the original chat and shows them as the user
scrolls. A page may miss rows that share its boundary timestamp. An empty
sample ends the current scrollback without certifying the start of history or
closing a saved gap.

The saved-message search in a conversation can find and open the newest cached
matches through a chosen local date. It reads the account and chat cache and
leaves native history gaps open.

On API 1.18 or later, **Check server history** in the date form also makes one
bounded opcode 49 request using the end of the selected local date, up to 100
rows. MAX discards replies at or after the cutoff and omits removed messages.
The results are a separate preview without actions or attachments opening. The
request leaves saved messages, gap tracking and cursor state unchanged.

Future timestamp/ID pagination must first prove the server boundary semantics and
count cap, preserve overlaps, and fail while keeping the gap open when same-ms
saturation cannot progress. It must never turn an ambiguous/repeated page into
`exhausted=true`, drop the cursor to signal completion, or subtract one millisecond
and silently skip messages. Date jumping and gap filling remain undeclared.

## Pinned primary source evidence

The implementation was checked against PyPI `maxapi_python-2.5.0` source and
[PyMax commit c4cb917d354a1179be625925530d72c8aaa969ff](https://github.com/MaxApiTeam/PyMax/tree/c4cb917d354a1179be625925530d72c8aaa969ff).
The inspected `app.py`, `base.py`, auth service, message service/payloads,
session models, and LICENSE are byte-identical between those two source snapshots.

- `base.py`: `connect()` connects once; `start()` owns a separate reconnect/relogin
  loop. This adapter uses `connect()`, `wait_closed()` and its own SDK account task.
- `app.py`: injected store loading/saving, handshake device identity, token rotation,
  login snapshots and `invoke`'s single connection request. Library reconnect and
  automatic token deletion/relogin are disabled.
- `api/auth/service.py`, `auth/sms.py`, `auth/qr.py`: actual phone/code/password and
  QR request/check/confirm service calls and millisecond QR interval/expiry.
- `api/messages/service.py`, `api/messages/payloads.py`: actual literal payload,
  response model, timestamp-only history request and absent page-cap evidence.
- `dispatch/mapping.py`, `base.py`: real message/edit/delete/chat callback routing.
- `session/models.py`: token, phone, device/user agent, instance ID and sync state
  preserved by the custom store. Legacy `Auth` versus newer `sessions` migration
  is a separate future synthetic workflow; no old database is opened here.

No GPL code or third-party history implementation was copied. All MAX server
acceptance, cursor semantics, source completeness, device acceptance, QR behavior,
and send deduplication remain unverified against a real account.


## Fresh profile cards

`profile.get` uses the authenticated adapter identity only as the target of a new
single-user read; no field is taken from the cached LOGIN contact or account
label. `contacts.info` accepts one positive canonical user ID and uses the same
bounded native read. The locked PyMax `FetchContactsPayload` binds
`CONTACT_INFO`32 to `contactIds`. Cache-first `get_user/get_users` are deliberately
not used. The first-party pinned web source binds32 to the complete contact
record with required id/updateTime/names and selects original `ONEME` first/last
names, separate from `CUSTOM` address-book labels.

Exactly one full matching card and one original nonempty name are required.
Observed first/last name, literal description and positive numeric phone are
projected; absent optional fields stay absent. Empty bio is preserved and zero
phone is omitted. No avatar URL becomes a local path, and links, birthdays,
contact/account flags and presence are not assigned unproved Profile meanings.
A missing/partial/foreign/duplicate card never produces a fabricated name.

One native call is made per request, with at most four admitted card reads per
account Runtime and the configured request timeout. Original adapter/client,
authenticated self identity and epoch/generation are rechecked after awaits;
stop/reconnect/replacement or cancellation cannot return an older owner's card.
No receipt, send, profile/contact mutation or cache upsert is emitted. Name and
bio output sizes are bounded. This addition awaits the shared cloud gate; no
live-server profile/account was read during development.


## Attachment and avatar evidence

The pinned first-party bundle binds single-message reads to command 71 and
scoped file, video and audio source requests to 88, 83 and 301. Its file action
passes the actual attachment ID and original message and conversation, and
receives `{url, unsafe}`. This adapter refuses server-flagged unsafe files while
there is no approved override in the frozen contract. Downloads take their
source from a fresh native read. Media and avatar URLs remain internal to the
plugin. HTTPS uses a bounded stream and credential-free public-address resolver,
including revalidation at redirects. The account cache receives a private
regular file only after the complete body and exact declared length, if present,
have been checked. The existing App media job owns publication of full attachments
against its original message revision. Avatar downloads have a plugin method and Core event. The guarded App profile
viewer uses the latest photo returned by command 39 for the observed user. The
chat list still draws initials.

On stable API 1.20 or newer, the Native MAX adapter also advertises
`media.download_bounded_http`. A bounded download of a selected photo, video,
voice clip, or supported album item requires an identity-encoded HTTPS response
with one positive `Content-Length` within the requested cap. The final body has
to match it before the cache file is published. Documents retain their exact
integer size from the native message.

The first-party upload flows use commands 80/82/87 and the optional failure in
notification 136 before a single command 64 sends the prepared attachment. A
photo uses the returned token and photo identity, and a document/video uses the
identity reserved by MAX. A sent message has to match that exact identity,
conversation, authenticated sender and caption. The selected file is held through
its upload and closed before message dispatch. Timeouts or malformed responses
after dispatch have an unknown outcome and never replay automatically.

In the pinned MAX Web bundle `D0OzoqHp.js`, `eN` maps the ordered attachment list
to the native send payload. Album send holds every staged file before any upload
and closes all files before dispatching one command 64 with all prepared items in
order. The returned message must confirm the same order and exact attachment
identities. API 1.18 album downloads reread that message in its original chat and
select the exact kind and attachment ID. The cache uses a new private file for
each download. A message with unsupported album items retains its original text
and attachment count.


## Group and account evidence

The pinned first-party web client uses chat information 48, chat updates 55,
join/leave 57/58, member pages 59, contact mutation 34 and phone lookup 46.
The ordinary group creation uses command 64 with a `CONTROL` attachment carrying
its requested title and member identities. `chats.get` returns current metadata
and permission observations. The app binds the metadata to the owning MAX plugin
before issuing existing reviewed group edits. Private invite rotation consumes a
bounded per-run review digest and verifies it against the current native link
before dispatch. The link only appears in a direct reviewed observation and is
excluded from chat upserts. Member cursors use the exact
native continuation marker, scoped to the adapter run and observed query.
This native marker is a separate mechanism from timestamp-only message history.

First-party commands 16 and 22 return profile and privacy fields, respectively.
A reviewed profile edit uses a fresh `CONTACT_INFO` response for the connected
account. The native response must explicitly supply the optional last name and
bio, including an explicit empty or null value. A single-use review expires
after 60 seconds. Command 16 runs only after a fresh read matches the original
revision and fields. Its response must confirm the same account and the exact
reviewed profile fields. A lost or contradictory response produces an unknown
outcome. Privacy reads use actual LOGIN/config
observations. Only exact enum-backed rules which were present are returned, and a
lost setting write invalidates the previously observed value. MAX has not yet
established stable device session IDs for the frozen sessions contract.

Command 50 marks the actual target message time obtained by a fresh read, never
local wall time. It requires the authenticated user's current server marker and
validates the returned marker and unread count. Only an exact target marker can
produce a local read event for this message. Commands are issued once after
preflight and uncertain writes are never replayed.


## Reactions, polls, forwarding and pins

MAX's own reaction policy reads the synchronized `POPULAR` catalogue (commands
27 and 28) and chat restrictions (258). Message reads expose current reactions
returned by the message or the scoped command 180. An add/clear uses command
178/179 once, then verifies the caller's reaction in the native acknowledgment
or fresh scoped read. Standard emoji selection is bounded to one.

Ordinary polls use command 64 with returned poll and answer identifiers. Voting
uses 304 and validates the server's chosen-answer bits. Closing uses command 67
with the original poll ID, flags, and unchanged options. The avatar, photo and
video URL paths are separate from these mutation acknowledgments. Forwarding
checks the nested source message and conversation in the command-64 reply.

Typed-chat pin operations use 242 and require an exact action, conversation and
message match in `pinnedMessagesState`. A read uses 241 for the actual message
page. A separately matched observation of 240 before and after the page can
identify a whole pin list when the reported count equals its unique rows.
Pin continuation remains explicit and unsupported when those conditions fail.


## Folders

The first-party client reads folder order with 272 and resolves any missing
folder records with 273. Every referenced custom row is accounted for. The
[pinned Web client](https://web.max.ru/_app/immutable/chunks/D0OzoqHp.js),
SHA-256 `3d300974d8508a3674a5f56e4be618249fb4dea8661044398fbc96f91b32a181`,
gives explicit inclusions and favorites precedence, combines chat categories
with OR, and combines state conditions with AND. The saved chat picker uses
those predicates for ordinary dynamic definitions and counts unobserved evidence
as unknown. Zero unread count without an observed mark does not confirm read
state, and a missing mute value stays unknown. Organization subjects, widgets,
and special folder options remain unsupported. Native built-in folders are
outside the custom folder manager. App create, rename, membership changes and
delete use the original account proof with the normal folder lane. The native
connector checks a fresh editable manual definition and preserves observed
fields in command 274. The exact returned definition must agree before
success. Deletion (276) requires the returned folder order to match the fresh
original order with that exact folder removed. Mutations are serialized per
account. MAX has not established a cross-device conditional-write marker.

The MAX rule editor exposes the contact, non-contact, group, channel and bot
categories and the [sound and unread filters](https://help.max.ru/help/folders/nastroiki_papok/kak_nastroit_philtry_dlya_papki_s_chatami).
Review uses an exact native-definition fingerprint from the fresh account read.
It is retained by App and compared against a new native read before one 274
write. The update preserves explicit chat and favorite order, title and emoji.
The full returned definition must confirm the new rules and the preserved
fields. Lost or conflicting acknowledgments remain unknown and nonretriable.


Chat mute uses the native notification setting `dontDisturbUntil` from LOGIN,
configuration notifications and command 22. MAX's original indefinite mute
sentinel stays visible as muted, while the app offers timed mute and explicit
unmute. The connector requires a fresh active group/channel membership and an
actual scoped configuration observation. It sends one exact chat setting and
requires the result to confirm that chat and value. Missing, foreign or lost
acknowledgments invalidate the prior value. Forcing a chat unread can change
its message read watermark in the first-party client. The adapter leaves the
frozen manual unread flag unavailable while a mark-only clear is unproved.
