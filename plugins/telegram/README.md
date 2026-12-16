# Telegram plugin

The Contact Hub Python SDK runs one process for Telegram. Each started account owns its Telethon client, its event handlers, its login flow and a SQLite session. The source plugin uses API 1.11.0 and pinned Telethon 1.46.0/layer233. API1.10 peers retain joining but cannot use the reviewed self-only history-clear profile. API1.9 peers retain creation but cannot join by link. API1.8 peers retain existing photo upload/removal and other features; creation is unavailable on those peers. Mixed API1.7 peers retain the verified removal subset. The bounded original photo upload/replacement subset passed the combined cloud gate below. The dependency lock pins the client, proxy support and transitive dependencies. [Telethon release](https://pypi.org/project/Telethon/1.46.0/) · [Upstream MIT license](TELETHON-LICENSE)

Current verified baseline: native102/127 after full cloud run47410604416 (Telegram4513), paired with App127/API1.11/schema16, including explicit bounded original-account static profile photo viewing, reviewed original-account bounded self-only whole-chat history clearing, original private-invite nonforum supergroup joining, original private basic group creation for self plus one chosen existing ordinary contact, bounded original static group photo set/replacement and existing removal, bounded aggregate join-request paging, original selected-pair preview and one approve/decline answer, selected-user administrator promotion/fixed-rights editing/rank-absent demotion and its API1.6 preview, original ordinary-member permanent ban/pure unban and its API1.5 preview, original one-contact group invitation and its API1.4 preview, three ordinary-member defaults plus eleven modern sending defaults, existing self-owned permanent invite link reuse/rotation, supergroup slow mode, group title/description, manual folder create/rename/delete/membership deltas, finite timed mute/unmute, conservative auto-delete and the four scheduled queue methods. Paired App78 VIDEO playback passed real VP9 alpha pixels/play/seek/loop/Close in native WebKit. TGS GUI animation remains unfinished.

ADR0072 profile-photo viewing passed full same-source
[Verify47410604416](https://github.com/C0fuge/66640debf9f91471/actions/runs/47410604416),
including the real ProfilePhoto purpose/native WebKit decode/route/Close/old-token
refusal gate and required actual SDK/Host boundary. Four first EN/RU desktop/375
surfaces were inspected. `profile.photos` keeps its frozen actual-path contract;
App always requests limit1 and privately adopts only a genuinely guarded cache
file. Native accepts omitted/null/1 limit; other valid positive limits refuse.
One original human self/target, one listed full static photo, same original DC,
<=2MiB and genuine bounded chunk/EOF checks are required. No cross-DC sender,
redirect/reference refresh, alternate photo/size retry, gallery or completeness
claim. Empty means only no photo returned for this request. Actual raw/executor/
Host writer/read work drains before release; cancellation cannot release its
original account-root deletion veto. Paths never reach UI. Real-account acceptance
remains pending; MAX support and photo mutation are outside this checkpoint.

ADR0069 creation passed full same-source [Verify46946082134](https://github.com/C0fuge/66640debf9f91471/actions/runs/46946082134),
with App120/native98/API1.9, UI564 and SDK562 tests. Six first EN/RU desktop/375
form/review captures were inspected once. Real-account acceptance remains pending.
This bounded checkpoint adds
`group.preview_create` and the narrow frozen `group.create` profile for exactly
one reviewed existing ordinary contact, a safe exact title and the freshly
observed account default auto-delete period (including explicit integer0).
Both capabilities require the actual original API1.9 initialize request, exact
registered handler/method/capability identities, the raw four-key decoder and
pinned original sender/receive functions. No cached DTO, photo/source authority,
contact creation, description, photo, helper, retry or rollback grants creation.

The metadata-only review joins the same ten-family combined64 ledger and actual
four-job settings pool/account lane/sync lock. Its Native60 deadline starts before
preview awaits and never renews; the App has its own independent deadline.
Final work consumes the one-use exact intent, repeats original full self/contact/
TTL reads, sends one raw CreateChat, then requires a genuine rich InvitedUsers
ACK with a new basic Chat and creation-service witness plus fresh exact two-person
Full roster and targeted Dialog/self/contact/TTL reads. Native emits only chat_id.
Missing invitees, unfamiliar ACK effects, post-state drift and any possible-write
loss remain unknown and nonretryable. Original sender/read futures drain before
any correlated response, even after cancellation; losing the sender completion
channel intentionally retains the job until process exit. Only a genuinely
settled never-dispatched job or one of the five exact allowlisted raw Telegram
rejections may emit the fixed closed refusal detail. The Host must independently
correlate its original pending request; App adoption still requires its original
owner, targeted canonical getter and conditional absent-row ingestion.

ADR0060 adds verified existing self-owned permanent group invite reuse
and rotation through the frozen `group.invite_link` seam. The shared `chats.get`
Full read is pure and exposes a transient authorized `group_invite_link`
namespace; sibling metadata/slow-mode proofs never retain its bearer URL. Reuse
requires exact fresh preflight and sends no mutation. Rotation sends one
`EditExportedChatInviteRequest(revoked=True)`, requires the exact pinned replaced
constructor and a matching Full readback. Missing, foreign, restricted or
unusable permanent links remain unavailable; no export/create/legacy fallback
or invite enumeration exists. The bounded native84 subset passed full cloud run46598782761 with paired App95
controls. Missing-link creation remains follow-up. Fixtures contain synthetic links only.

## Install and check

Run from `plugins/telegram` in a repository checkout with Python 3.12 or newer and uv.

```sh
uv sync --locked
uv run --locked pytest -q
```

The host discovers `plugin.json` and runs `./.venv/bin/python -m telegram_plugin`. For a runtime-only install use `uv sync --locked --no-dev`. The source checkout supplies the SDK from `../../sdk/python`.

Enter the numeric `api_id` in account settings and the application’s `api_hash` in the secret field. The optional SOCKS5 host, port, username and password are account settings. The Core keeps credential settings in its own keyring namespace. If a credential setting is absent, Telegram can still use its value from a legacy runtime secret bundle. The host supplies each account's private `state_dir`. The plugin writes `telegram.session` there with mode 0600, inside a mode-0700 directory. Phone numbers, login codes and passwords submitted during sign-in stay in the flow. Telethon also maintains its own entity and update state inside the session database. Contact Hub owns the message cache. Legacy session migration belongs to the later importer. [Telegram application credentials](https://core.telegram.org/api/obtaining_api_id) · [Telethon sessions](https://docs.telethon.dev/en/stable/concepts/sessions.html)

The verified ADR0061 subset adds `group.set_permissions` for exactly
`invite_users`, `pin_messages` and `change_info`, using inverse Telegram ban bits.
A partial patch preserves every other pinned flag and the explicit zero date.
It supports original whole basic/private unlinked ordinary supergroups with
fresh creator or all-four administrator rights; public/linked defaults are
read-only. One shared Full read projects the three defaults. Writes require
pinned receive-decoder raw mask/date provenance, one rich target-rights ACK and
one fresh Full readback, including equal patches. Unknown flags, missing evidence,
unsupported dates and lost confirmation fail closed. No helper reset, member
mutation, retry, optimistic cache update or lost-update protection is provided.
The fourth proof family shares the existing account lane and combined64 capacity.
This native85 subset and paired App97 controls passed full same-source cloud
Verify46612085598. Real-account acceptance remains follow-up.

ADR0062 extends that existing setter with an advertised fourteen-key profile:
the original three, text, six independent media types, stickers/GIFs/games/inline
bots together, link previews, polls and reactions. Supported modern defaults have
no legacy send aggregates, equal sticker-group bans and no allowed previews
without allowed text. Other sending forms retain exactly the three original
switches, preserving their unusual flags. A caller must explicitly submit both
choices when needed for the text/preview dependency; no dependent edit is added.
The ordered fresh writable list and exact profile bind the original proof. Old
three-key runs retain their original namespace. This source extension reuses the
verified receive evidence and existing one-attempt settlement flow; it changes no
method inventory. The extension and paired App97 controls passed full same-source
Verify46623577423, with new EN/RU desktop/mobile capture inspection.

## Implemented wire methods

| Capability | Methods | Behavior |
| --- | --- | --- |
| `group.join_by_link.preview` + `group.join_by_link` + `chat.get` | `group.preview_join_by_link`, `group.join_by_link`, canonical `chats.get` | Verified native100/API1.10: original private ordinary nonforum supergroup Peek/Full review, one raw import, strict wrapped ACK/self-join witness and fresh membership confirmation. Unsupported/Already observations cannot authorize Join. Unknown effects remain nonretryable. |
| `topics` | `topics.list` | Bounded ordinary full supergroup forum pages, exact native triple/mode cursor and safe observed topic/draft metadata; no hydration, cache/upsert or management claim. |
| `topics.manage`, `topics.pin` | `topics.create`, `topics.edit`, `topics.pin` | Candidate original-run ordinary forum writes: one actual write per forum/four total, exact create random-ID correlation and full post-read; edits/pins await canonical partial metadata ACK even for no-ops. Unknown creation never retries. Awaiting combined cloud gate. |
| SDK lifecycle | `initialize`, `ping`, `account.start`, `account.stop`, `shutdown` | Background connection, sign-in state, bounded network reconnect, initial sync, per-account stop and EOF cleanup. A failed initial sync reports a status error or retry. |
| `sessions` | `sessions.list`, `sessions.terminate` | Native-only candidate: bounded observed device authorizations, explicit noncurrent termination or all-other termination; true ACK and fresh final native read. No App/UI controls yet. |
| `bots.commands`, `replies.list` | `bots.commands`, `replies.list` | Native-only candidate: personal full-info command contexts and exact native reply-root pages, including verified broadcast discussion routing; no button writes or App/UI yet. |
| `seen_by`, `translate` | `messages.seen_by`, `messages.translate` | Native-only candidate: original-run own-message reader observations and exact addressed ordinary text/caption translation; bounded native results, private read-date privacy retained and exact lowercase two-letter languages. No App/UI or read receipts. |
| `auth.interactive` | `auth.begin`, `auth.submit`, `auth.cancel` | Phone/code and QR login, including rejected input, expiring QR tokens, and Telegram's optional two-step password challenge. |
| `profile.photos` | `profile.photos` | Verified native102/App127: explicit original human profile observation, one bounded static photo on original sender DC, actual private cache path and genuine guarded image session; no gallery, save, fallback or completeness claim. |
| `contacts.info`, `profile` | `contacts.info`, `profile.get` | Exact full-user and authenticated own-profile metadata. Bounded original-run reads, no photo download; verified in combined cloud run46316723398. |
| `common_chats`, `blocked` | `contacts.common_chats`, `blocked.list`, `blocked.set` | Candidate bounded native common-chat prefix and anchored main user-blocklist pages; block/unblock requires actual BoolTrue and exact full-profile post-read, with no automatic retry. Awaiting combined cloud verification. |
| `lookup.username`, `lookup.phone`, `contacts.edit` | `lookup.username`, `lookup.phone`, `contacts.set` | Candidate read-only peer resolution and bounded confirmed add/remove/contact-field updates; privacy-safe phone lookup has a persistent three-second attempt limit. Unknown omitted existing fields/clear gaps refuse before mutation. Awaiting combined cloud verification. |
| `chat.sync`, `contacts.list` | `chats.sync`, `contacts.list` | Dialog metadata, preview messages, full chat membership snapshot and contacts. Bulk sync waits for host acknowledgements. |
| Required history, `history.jump_to_date`, `history.fill_gap` | `messages.fetch_recent`, `history.around`, `history.fill_gap` | Newest-first recent, older and date-centered pages, oldest-first gap pages with exclusive endpoints. Cursors encode direction and account/chat/topic scope. |
| Required text send, `send.entities`, `send.silent`, `send.no_webpage` | `messages.send` | Plain or formatted text, replies, topic root, silent delivery and preview suppression. A supplied client ID determines the MTProto random ID. A successful acknowledgement echoes the client ID in the returned message and a message upsert. |
| `comments.send` | `messages.send` with `comment_to` and `comment_review` | One direct formatted comment beneath a broadcast post. The originally displayed discussion chat and root must match fresh Telegram reads. A confirmed reply belongs to that discussion. The isolated action leaves no local echo or automatic retry. |
| `messages.get`, `edit`, `edit.caption` | `messages.get`, `messages.edit` | Chat-scoped lookup, text/caption and entity edits, preview suppression, unchanged-edit retries. Media replacement is unsupported. |
| `delete`, `delete.for_me`, `forward`, `forward.drop_author` | `messages.delete`, `messages.forward` | Batch deletion and forwarding with complete chat validation before mutation; silent forwarding and author/caption removal. Channel deletion only for me is rejected. Scheduling is unsupported. |
| `chat.get` | `chats.get` | Reads one ordinary dialog and returns its ID, kind, pin, manual unread mark and archive state. The caller receives the observation in the response. |
| `group.photo` + `group.photo.upload` + `chat.get` | `group.preview_photo`, `group.edit_photo`, existing `chats.get`; Host `sources.group_photo` | Verified native96/API1.8: explicit original static photo set/replacement using request-bound Host bytes, strict square RGB8 PNG subset, one reviewed upload/edit and new-photo ACK plus fresh full readback. Existing omitted-path removal remains available. Verified in46892902406; other image formats and group types remain unfinished. |
| `group.create.preview` + `group.create` | `group.preview_create`, `group.create` | Verified native98/API1.9: one original private basic group for self plus one selected existing ordinary contact, exact reviewed title and fresh inherited default TTL; one raw create, rich acknowledgement and full exact two-person confirmation. Other group kinds, descriptions/photos, retries and repairs remain unsupported. |
| `chat.flags`, `chat.pin`, `chat.mark_unread`, `chat.archive` | `chats.set_flags` | Pins, manual unread marks and archive moves on ordinary dialogs. A single-dialog observation confirms the requested flags. A partial or interrupted write can require a refresh. |
| `pins.list` | `pins.list` | Bounded newest-first pinned-message search with exact topic and original-run continuation. Short slices retain continuation. Verified in cloud run46313636422. |
| `pin`, `unpin` | `messages.pin`, `messages.unpin` | Silent and personal private-chat pins, one-message or all-message unpinning, including paged unpin acknowledgements. |
| `read_receipts`, `typing`, `drafts.sync` | `read.send_receipt`, `typing.send`, `drafts.save` | Explicit chat/topic receipts and supported typing actions; formatted chat drafts and explicit clearing. Topic draft writes are rejected until their clearing semantics are verified. Server timestamps are authoritative. |
| `mentions.unread` | `mentions.list_unread`, `mentions.read` | One bounded oldest-first incoming mention-ID batch and explicit whole-group or verified-topic read-all. Acknowledged continuation is bounded; ambiguous writes are never replayed. Ordinary groups/megagroups only. |
| `members` | `members.list` | Verified: bounded native channel participant pages and version-bound complete basic-group roster paging. Pages grant no mutation authority; verified in46324321750. |
| `join_requests` + `join_requests.preview` | `join_requests.list`, `join_requests.preview_answer`, `join_requests.answer` | Verified native94/API1.7: bounded aggregate date/InputUser paging, explicit selected-pair preview and one answer on a current-actor-owned permanent request-gated invite. Rich RPC ACK plus fresh complete readback; verified in46771803215, with explicit causal limits. |
| `members.ban` + `members.ban.preview` + `members` | `members.preview_ban`, `members.ban` | Verified native89/API1.5: pure original pair preview, one ordinary-member permanent view ban or exact pure-ban removal, rich participant ACK and independent targeted readback. Verified in46730722125. |
| `members.admin` + `members.admin.preview` + `members` | `members.preview_admin`, `members.set_admin` | Verified native91/API1.6: pure selected pair preview, explicit base access plus eight fixed privileges, literal-rank-preserving edits and rank-absent demotion; strict transition ACK and targeted readback. Verified in46751386437. |
| `media.search` | `media.search` | Verified: eight explicit native filters, literal optional query, bounded newest-first pages and signed original-run continuation; verified in46324321750. |
| `media.download`, `avatars` | `media.download`, `avatars.download` | MTProto photo/document full files and static thumbnails, plus small/big user/chat avatars. Private atomic cache writes, cancellation cleanup, per-account download queue (larger priorities first), 2 GiB attachment and 16 MiB avatar limits. External web-document URL downloads are rejected. |
| `send.file`, `send.as_file`, `send.spoiler`, `send.voice`, `send.ttl` | `messages.send_file` | Validated local regular files up to 2 GiB, JPEG/PNG photos, and voice notes with supplied duration. Literal captions with explicit UTF-16 entities, MIME/name overrides for documents, replies/topics, silent delivery, spoilers and TTL fields. Automatic mode selects JPEG/PNG photos and sends other files as documents. Video/video-note uploads and scheduling are rejected. |
| `send.album` | `messages.send_album` | Two to ten photos or documents, with per-item captions/entities/spoilers/file flags, optional first-item caption, replies/topics and silent delivery. Whole-batch validation precedes upload. Mixed photo/document albums, voice/video items, conflicting first-item captions/entities and scheduling are rejected. |
| `polls.create`, `polls.vote`, `polls.close` | `polls.create`, `polls.vote`, `polls.close` | Two-to-ten-answer plain/multiple-choice polls and quizzes, anonymity, correct-answer index, literal explanations with UTF-16 entities, relative closing period, replies/topics and silent creation. Vote/retract using returned opaque answer IDs; confirm the actual selection and closed state. Scheduling/quote replies remain unsupported. Closing polls with attached poll/solution media is explicitly rejected. |
| `reactions.set`, `reactions.custom`, `reactions.who` | `reactions.available`, `reactions.set`, `reactions.who` | Account limits and explicit chat reaction policy; full ordinary emoji/custom-emoji selection, clear and big reactions; scoped reactor pages with actual server continuation; full personal snapshots and addressed live updates. |
| `reactions.unread` | `reactions.list_unread`, `reactions.read` | One bounded oldest-first unread-message ID batch; acknowledged mark-as-read for a whole chat or a verified group/bot forum topic. Confirmed server continuations finish before success; errors/cancellation are never replayed. |
| `folders` + `folders.matching` | `folders.list` | API 1.3-only complete ordered definitions with typed Default/custom/chatlist semantics. This read grants no mutation rights; explicit manual writes use the separate fresh proof described below. No dynamic roster or hydration. |
| `stickers.favorites` | `stickers.favorites`, `stickers.set_favorite` | Complete fresh ordinary favorites; exact issued-document desired Add/Remove, native Bool acknowledgement and fresh postread. No sending, purchase or reference refresh. |
| `stickers.send` | `stickers.send` | One original-issued ordinary sticker attempt, exact native outgoing confirmation or unknown outcome. No upload, document refresh, resend, purchase or automatic retry. Verified in native68/full cloud run46381642328; no live-account experiment. |
| `stickers.manage` | `stickers.install` | Candidate native69: exact original ordinary pack desired Install/Remove, fresh full pre/post target attestation, Success and Archive accepted with explicit archive-effects warning. No affected-list claim or automatic retry. |
| `stickers.search` | `stickers.search` | Candidate native70: explicit literal ordinary pack search; complete typed preview validation before local prefix. Issues only opaque p; no document search or cover-document authority. |
| `stickers` | `stickers.recent`, `stickers.packs`, `stickers.pack`, `stickers.thumb` | Fresh ordinary-sticker catalog, server-order installed packs, complete verified pack documents and explicit static thumbnail reads. Account/runtime-scoped opaque references; no search, sending, management, emoji/mask catalogs or animated playback. |
| `gifs`, `gifs.search`, `gifs.send` | `gifs.list`, `gifs.search`, `gifs.thumb`, `gifs.clip`, `gifs.send` | Saved MP4 and Telegram's configured inline GIF provider. Opaque references belong to the account run and original catalog. Explicit static previews and clips have 2 MiB and 16 MiB limits. One original Telegram send uses the saved document or the inline query/result pair. |
| `custom_emoji`, `emoji.animated` | `emoji.packs`, `emoji.pack`, `emoji.custom_files`, `emoji.animated` | Installed custom emoji catalogs and explicit emoji file reads. Standard animated emoji use Telegram's animated emoji sticker set. |
| `stickers.play` | `stickers.clip` | Explicit original-issued full ordinary TGS/WebM retrieval to a private PathResult. Local limits: positive TGS <=256 KiB, WebM <=8 MiB, declared/actual size exact. TGS retrieval does not provide GUI animation rendering. |

Entity ranges use UTF-16 units. The handshake lists each supported outbound entity type. Incoming named mentions carry the Telegram user ID. Message and draft events preserve Telegram’s marked peer IDs and forum topic IDs where supplied. Forward attribution, quote entities/offsets, service actions, pin/silent flags, reply counts, TTL and bot/effect IDs retain their known fields. Incoming photos/documents retain kind, dimensions, size, filename, MIME, duration, packed voice waveform, audio title/performer, spoiler and sticker metadata without probing files. Poll snapshots preserve questions, answers, known counts/selection/correctness, quiz explanations and server-reported close dates. Unmapped service action types stay visible as an `other` action with their type name. The new/edit/delete, inbox/outbox read and draft listeners forward the fields they know. A DM deletion can omit the chat ID. Other unimplemented message fields remain absent. The server may report a duplicate random ID without returning the original message after an interrupted send. The plugin requires a matching acknowledgement before reporting success. [Telegram sendMessage](https://core.telegram.org/method/messages.sendMessage) · [Plugin contract](../../docs/plugin-api.md)

Basic text replies require an observed outgoing message with the exact reply ID, peer and topic before client-ID correlation. A short send acknowledgment contains no reply header: one exact sent-ID read recovers it, without replay or hydration fanout. Missing/contradictory metadata and every post-send read failure, including cancellation or FLOOD_WAIT, remain unknown. General topic None/1 variants are not guessed or copied from the request. Ordinary nonreply sends and quote replies retain their existing paths.

Poll answer IDs are scoped to the poll and preserve opaque Telegram bytes through bounded base64url/digest identifiers; votes resolve them against the current target's actual answers. Minimal/common results never invent a personal choice, missing vote count or unknown correct answer. Addressed live updates and previously observed poll targets are refetched within that account, with a bounded 2,048-target in-memory index. Addressless channel broadcasts for unobserved/evicted targets cannot be assigned a chat and are not fabricated; a later history/get refresh obtains them. The index is not persisted across account restarts. Question/answer rich entities, poll attachments, detailed voter identities and newer eligibility fields have no matching fields in the frozen Poll DTO; its question/answer strings stay literal, and Telegram enforces voting restrictions. These are limits of the current view, not a claim of complete upstream poll parity. Poll creation has no client-id token in this contract: lost acknowledgement remains ambiguous and is never automatically replayed.

Omitted answer rows remain unknown for personal choice and correctness, even in non-minimal results; a reported non-minimal total of zero is evidence that nobody has chosen an answer. This follows the official Desktop client's [poll-result application](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/data/data_poll.cpp#L178-L213) and [listed-answer handling](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/data/data_poll.cpp#L282-L307), rather than treating an absent row as a negative flag. A contradictory explicit topic in a scoped poll-result response is rejected before any snapshot is combined or published.

`messages.get` attempts one scoped personal-results hydration when the fetched poll is minimal or lacks result rows, using its already-fetched message envelope. This gives an application refresh a way to obtain personal choices without another message fetch. Missing rows remain unknown even after hydration; messages without polls add no poll RPC.

Ordinary reactions use the locked [sendReaction](https://core.telegram.org/method/messages.sendReaction) and [full reaction read](https://core.telegram.org/method/messages.getMessagesReactions) requests. `reactions.available` reports active non-premium/premium emoji for the current account, explicit group/channel `All`/`Some`/`None` policies, and the account's reported `reactions_user_max_default` or `reactions_user_max_premium` limit. `Some` may list particular custom keys without allowing arbitrary custom emoji. Chat `reactions_limit` counts unique reactions from everybody and is never substituted for this account's selection limit. The advertised 100-selection ceiling is a plugin resource bound; Telegram enforces the account's actual allowance and chat restrictions. An absent full-chat policy is reported as unknown via an error rather than guessed to mean unrestricted or disabled. [Reaction policy and limits](https://core.telegram.org/api/reactions)

`reactions.set` replaces the ordinary selection in the supplied order, including an explicit empty-vector clear and the `big` flag. Emoji strings retain variation selectors and custom document IDs remain decimal strings. A write requires a matching full personal acknowledgement or one scoped read that confirms the requested set; a timeout or incomplete/mismatched confirmation remains uncertain and is never replayed. Paid keys are rejected before dispatch, and this method never sends Stars. Paid incoming counts and our own known count can be preserved when the full leaderboard is supplied; missing personal paid metadata leaves the replacement reaction array unreported.

Minimal/common [reaction snapshots](https://core.telegram.org/constructor/messageReactions) have no personal choices, while the frozen `Reaction.mine` is required. Those arrays remain absent rather than inventing false or clearing stored reactions; a complete empty array explicitly clears. `messages.get` attempts one scoped hydration for a minimal reaction view, independently of its existing poll hydration. Addressed live reaction updates validate the actual account/chat/message and any explicit forum topic before publishing; minimal events get a scoped full read. Saved-peer/monoforum scopes are not folded into ordinary forum topics. Recent reactor metadata is newest first and excludes all reactions marked as ours, including channel send-as identities.

`reactions.who` preserves marked peer IDs, available names, dates and unread flags from [server reactor pages](https://core.telegram.org/method/messages.getMessageReactionsList). Its opaque cursor binds the server offset to account, chat, message and exact reaction filter. Only absence of Telegram's `next_offset` establishes completion: short or empty pages with a continuation remain pageable. Invalid/nonadvancing/oversized offsets fail explicitly. Paid writes/balances and animation effect downloads have no advertised capability.

Unread listing follows the official Desktop's [initial oldest-batch request](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/api/api_unread_things.cpp#L141-L174): `offset_id=1`, `add_offset=-limit`, with the supplied forum `top_msg_id`. Returned IDs are validated against the actual chat/topic and ordered oldest first. The frozen `reactions.list_unread` method has no cursor or exhaustion field: one bounded response is returned, including a short/empty server slice without inferring global completion or scanning further. Invalid/foreign/duplicate/unavailable rows fail explicitly instead of becoming a partial success. [Unread-reaction request](https://core.telegram.org/method/messages.getUnreadReactions)

Scoped requests verify a full matching peer using the locked `channel.forum` or `user.bot_forum_view` flags before dispatch. Basic groups and ordinary private chats cannot receive topic operations. Verified forums' General topic has id `1` and may lack a message topic header; group and bot topics keep their exact IDs. Monoforum peer identities are not silently treated as ordinary topic IDs. [Telegram forum identity and General topic semantics](https://core.telegram.org/api/forum)

`reactions.read` sends only [readReactions](https://core.telegram.org/method/messages.readReactions), without also marking messages or mentions read. Success requires a real `messages.AffectedHistory` with zero remaining offset. A positive [affected-history offset](https://core.telegram.org/constructor/messages.affectedHistory) triggers another same-scope call only after that confirmed continuation, with a hard budget of **128 total read requests including the initial request**. A still-positive offset at that budget, nondecreasing/invalid acknowledgement, timeout, cancellation or other failure after dispatch becomes `NETWORK` with `outcome: "unknown"` and `retry_safe: false`; no completion is claimed and no write is automatically replayed. Read-only peer lookup and parameter validation before dispatch retain their original error classification. Cancellation releases the account's reaction lock, and no local reaction array, personal choice, or unread counter is reset from a guessed outcome. The same locked 1.46.0/layer-233 artifact cited below supplies both request constructors.

## Read-only media search

The explicit `media.search.kinds` list advertises all eight frozen kinds, rather
than `true`/default (which promises only six). The locked filters are Photos,
Video, Music, Voice, Document, Url, Gif and RoundVideo respectively. `round` hits
use the existing `video_note` presentation kind; a link hit stays literal message
text/entities without inventing a media attachment or downloading a web preview.
Document-family native filters may overlap; their hits are not silently filtered
again by the UI media kind. An optional query is passed literally, including
whitespace and markup, and is bounded to 8192 UTF-8 bytes.

One `messages.SearchRequest` reads newest first in the exact chat and optional
verified forum topic. Requested limits remain 1–200; each native page is capped
at 100. A nonempty short/inexact/count-equal slice retains continuation by its last
exclusive message ID. Full Messages, an empty page or ID 1 ends that traversal;
the returned server count is never used as proof of exhaustion. Foreign, duplicate,
unordered, unavailable, malformed or excessive pages fail as a whole. A complete
selected result is bounded to 4 MiB; auxiliary user/chat/topic vectors to 1024 each.

Signed opaque cursors bind account/chat/topic, exact kind and literal query
(including null versus empty) to the actual client run. Four active reads are
admitted without a waiting queue; the registry 120-second deadline covers peer
lookup, topic verification and search. Every actual awaited lookup checks the
original account/client/run before another read can proceed. Start, reconnect and
stop invalidate old cursors and pending results, including reuse of a client.
Search emits no receipts, history/message upserts, media I/O or mutation requests.

Native constructor/BinaryReader regressions and schema-checked SDK wire fixtures
cover all eight filters, page progress, signed scope/run boundaries, held-read
admission, cancellation, deadline and redacted failures. They passed full
cloud run46324321750; no real-account search has been exercised.
[Locked native search](https://core.telegram.org/method/messages.search).

## Members

`members.list` implements the exact `members` capability. `members.search`
remains absent. Bounded selected-user administrator changes, one-contact invitation
and ordinary-member permanent ban/pure unban are verified separately below. Every non-null query,
including empty text, is rejected through the existing `members.search` gate.
No query is silently ignored or simulated with a partial name filter.

For ordinary supergroups and broadcasts the locked `GetParticipants` filters
are Recent (all/default), Admins, Kicked (banned), Banned (restricted) and Bots.
The distinction between banned and restricted follows `view_messages`, not the
native `left` flag. Creator/admin/member/self/left records retain their observed
roles, actual rank and proved inviter/join date; a ban timestamp or promoter is
never relabeled as a join date or inviter. Full matching users yield safe contact
metadata, while a matching deleted UserEmpty can yield an honest ID-only contact.
Non-user banned/left peers cannot fit Member.user and reject the whole page.
No access hashes, native rights, avatar paths or raw extension payloads escape.

Each channel page has at most 100 records (requested limits 1–200), with hash 0.
Short/count-equal pages retain continuation by the actual native offset; only an
empty page ends that channel traversal. Native totals describe the requested
filter, not a guessed full chat inventory. Missing/duplicate/minimal users,
contradictory filters, exact repeated pages and malformed/oversized results fail
without dropping rows or returning successful empty placeholders.

Basic groups use one full `GetFullChat` roster, bounded to 512 records, before
filtering all/admins/bots and local paging. Version plus the whole projected-roster
digest binds its cursor; a changed roster requires refresh. Forbidden or migrated
rosters are errors, never total 0. Basic-group banned/restricted rosters, private
peer lists and monoforums are explicitly unsupported. No permission is inferred
from a cached admin badge, and hidden/private native errors retain their meaning.

Four actual original-run reads are admitted without a waiting queue, using the
registry 120-second whole-method deadline and per-await client/run checks. Signed
cursors bind the exact account/chat/filter/null-query and run; start, reconnect
and stop revoke them. Selected metadata is bounded to 4 MiB and auxiliary vectors
to 1024. Reads emit no receipt, event, file I/O, cache write or member mutation.
The native constructor and SDK wire regressions passed full cloud run46324321750;
no real-account participant reads have been performed.
[Native participants](https://core.telegram.org/method/channels.getParticipants).

## Ordinary forum topic pages

`topics.list` declares only `topics:true`. It supports an exact full ordinary
megagroup forum, with explicit refusal for basic groups, broadcasts, private/bot
forums and monoforums. Only the locked layer233 GetForumTopicsRequest fields are
sent; there is no topic search or hydration fanout. A short, deleted, title-missing,
foreign or malformed topic causes whole-page failure rather than fabricated full
metadata. Literal empty titles, observed zero counters and absent native flags
(false) on a full constructor are preserved. No icon emoji is guessed; custom
emoji IDs and 24-bit icon colours are observed values. Read ID0 stays absent.

The default page size is32; limit1–200 is accepted and native pages are capped100.
Server topic/pinned order is retained. Signed run/chat cursors encode the actual
(date, top-message ID, topic ID) boundary plus the returned ordering mode and prior
page fingerprint. Creation-order pages use topic.date; activity-order pages need
the exact available top message's date. A short page is not exhaustion. Empty
pages end; an initial unique full page whose validated count equals its size can
end. Changed mode, repeated page/triple or missing required continuation boundary
fails explicitly. This is a live paged observation, never a complete snapshot.

Last-message date/preview comes only from a unique same-chat/topic top message in
the native reply; no related message is ingested or turned into local authority.
An unavailable preview remains absent. An ordinary bounded text draft may retain
entities, its actual date and compatible same-peer reply ID. A native empty draft
is observed empty even when its optional native date is absent. Unrepresentable
media/rich/effect/suggested-post or foreign/quoted reply drafts are omitted as
unknown; they are never rewritten or cleared. No current-time timestamp is made up.

Four actual reads are admitted without a waiter queue. The registry60-second
deadline covers lookup, forum verification, request and projection. Each await
rechecks the original client/run; start/reconnect/stop revoke old cursors and
pending replies. Auxiliary vectors are capped1024, selected text32768 UTF-8 bytes
and the whole projected result4MiB. No upsert/complete event, receipt, typing,
cache/media IO or mutation is issued. Native serialized constructor and SDK/schema
wire regressions passed full cloud run46324321750; no real forum/account was used.
[Topic pagination](https://core.telegram.org/method/messages.getForumTopics),
[ordering mode](https://core.telegram.org/constructor/messages.forumTopics),
[full versus short information](https://core.telegram.org/constructor/forumTopic).

## Dialog archive

Archive moves use one `folders.editPeerFolders` request for the exact marked peer,
with folder `1` to archive and `0` to move to the inbox. These API peer folders
are separate from configurable dialog filters. An ordinary raw dialog's absent
or zero folder means inbox; `1` means archive. Unsupported folder IDs fail
explicitly instead of being guessed. This corrects Telethon 1.46.0's convenience
`archived` property, which treats any non-null folder, including explicit zero,
as archived. The exact locked request and response constructors are retained in
the audited 1.46.0/layer-233 source.
[Peer folders](https://core.telegram.org/api/folders#peer-folders) ·
[Folder mutation](https://core.telegram.org/method/folders.editPeerFolders) ·
[Raw dialog folder](https://core.telegram.org/constructor/dialog)

The setter shares the account sync lock, validates the exact dialog before a
write, and reads it again after every accepted `Updates` variant, including an
empty or `UpdatesTooLong` response. Archive moves may change pin state, so the
sparse acknowledged upsert includes the observed pin alongside archive state.
A mixed pin/unread/archive request is sequential; an earlier effect is never
rolled back or replayed after failure. Lost or malformed mutation replies and
lost core acknowledgements remain uncertain. Only an exact read establishes the
displayed state; the requested values never become local confirmations.

`chats.sync(include_archived=false)` keeps its complete inventory and emits
sparse archive/pin observations for archived rows while skipping their rich
metadata and message previews. This allows previously cached inbox rows to
converge after another client archives them. Bare `updateFolderPeers` updates do
not establish the full peer kind or pin state and do not trigger network read
fanout. Reconcile them through an explicit `chats.get` or `chats.sync`.

## Read-only sticker catalog

The base `stickers` capability implements all four frozen handlers. Each catalog
request sends hash zero and requires a full typed response. An unexpected
`NotModified`, missing/duplicate/foreign document, count mismatch or reference
budget failure is an error, never a fabricated empty/full catalog. Recent results
preserve server order and honor the supplied 1–200 limit (default 200); this method
has no completion field. Installed pack order is returned unchanged. Full packs
must match the requested numeric set/access-hash identity and contain exactly the
declared document count. Explicit document/emoji-group pack contradictions fail.
[Recent stickers](https://core.telegram.org/method/messages.getRecentStickers) ·
[Installed packs](https://core.telegram.org/method/messages.getAllStickers) ·
[Pack contents](https://core.telegram.org/method/messages.getStickerSet)

Public IDs are opaque receipts scoped to this account runtime. A maximum 4096
immutable references totaling 16 MiB are retained with LRU eviction; each reference
is capped at 2 MiB. Whole responses are staged and checked against a 192 KiB wire
budget before references are committed, so a successful response cannot evict its
own entries. The internal Catalog lock has at most 16 finite active/waiting slots;
the public installed-pack reads have the stronger actual-work admission below.
Evicted/foreign/stopped-runtime IDs return not-found. An evicted ID is never reused
when the same object is fetched again. Reference issuance is bounded by a 64-bit
counter; overflow requires an explicit account restart. There is no disk reference
map, arbitrary TL deserialization from public IDs or renderer path/URL resolution.

`stickers.packs` and `stickers.pack` share one nonwaiting actual read per account
ID and four actual reads per plugin, independently of thumbnail/send pools. The
original Account/client/Catalog/capability object/known self are captured before
any await; detail resolves the exact issued `p` reference synchronously then uses
that immutable InputStickerSetID even if another bounded batch evicts its token.
It never resolves a current replacement or uses a numeric/short-name fallback.
Fresh full native GetMe surrounds the single hash-zero pack RPC; cached input-peer
self is not attestation. Original control, fixed registry deadline and cancellation
are checked after Catalog admission/RPC/self awaits and immediately before the
synchronous whole-result reference commit. Recent/favorite read semantics remain
separate and unchanged; no new native method, capability or API version is added.

Lost callers signal cancellation while shielded jobs keep their actual lanes and
Catalog/RPC work until settlement. Start/reconnect/auth/stop revoke that original
work; stop disconnects and drains retained jobs, including cancellation-resistant
RPC and a disappeared drain waiter. No automatic replay, reference refresh, cache
write/event, receipt, thumbnail or animated-file IO occurs in either pack read.
The native full pack remains complete under its existing validation; App prefix
projection/installed-pack browsing is a separate paired layer, not completed by
this native prerequisite. Source tests include real TL constructors/codecs, actual
SDK NDJSON/schema, full/foreign/malformed suffixes, exact-token reissue, observed
installation changes, cached-self bypass refusal, held slots/native IO, four jobs,
lost callers/drain and deadline settlement. Runtime verification is cloud-only.

`pack_id` can be followed when an actual stable input-set ID/access hash was
observed. A recent short-name/special reference leaves its numeric pack identity
unknown. These methods accept their issued opaque IDs; the older numeric
`Media.sticker.pack_id` projection is unchanged and is not treated as an access
hash substitute. No message-pack-link UI integration is claimed by this slice.
Normal sticker documents are supported; custom-emoji and mask pack families stay
unadvertised. Known canonical MIME types map to static WebP, animated TGS and video
WebM. Unknown required formats fail explicitly rather than becoming static.
Missing dimensions/emoji stay absent; premium is derived from the documented
`videoSize.type=f` marker. No animation/effect is fetched during projection.
[Canonical formats and premium markers](https://core.telegram.org/api/stickers)

Thumbnail reads resolve only an issued immutable document reference. They select
explicit static PhotoSize/Cached/Stripped/Progressive previews; vector outlines,
video/effect thumbs and the main sticker file are never fallback sources. When no
supported static preview is available, the optional path is absent. Network reads share the
account download queue and use exact InputDocumentFileLocation scope, with a 2 MiB
byte cap and exact known-size check. Cached/stripped previews use the same cap.
Pinned Telethon's public `download_file` returns None on successful custom-stream
writes; actual bytes establish completion, not that return value.
[Preview constructors](https://core.telegram.org/api/files#handling-audio-video-and-vector-previews)

Thumbnail admission is separate and does not wait for the catalog network lock:
one actual job per account and at most four per plugin, with immediate busy
refusal. The issued document, original account/client/catalog/capabilities and
known connected self identity are captured before any await. Native self reads
before and after the work and checks at queue, download and publication
boundaries reject obsolete runs; there is no receipt healing or reference refresh.
The fixed registry deadline and caller/stop cancellation revoke adoption, while
the shielded actual job retains its download guard until native and filesystem
work settles. Lost drain waiters cannot release this ownership. Start,
reconnect, auth recovery and stop invalidate the original thumbnail control.

Only JPEG/static PNG/static WebP containers are published. Container signatures,
PNG chunk bounds/CRCs and PNG/WebP animation flags are checked; image decoding is
not performed. The bounded download finishes in memory before the existing held
directory/atomic cache writer publishes a private 0600 file. The returned inode is
checked against its held descriptor. Cancellation/error before publication leaves
no partial cache file. Actual filesystem work runs in one executor future per
admitted job, retained even through repeated task cancellation; real flush/fsync
is followed by an original-control check before atomic replacement. If revocation
is observed after a file was actually published, no path is adopted and the
already-published file is not fictionally rolled back or deleted.
Paths stay inside this account's cache; no external URL
download, SVG/TGS/WebM execution or renderer asset permissions are added.

Constructors and custom-stream behavior were inspected in the locked
Telethon 1.46.0/layer 233 artifact cited below. Synthetic tests exercise real TL
serialization, model projection, stale/foreign/evicted receipts, whole-response
budgets, malformed/NotModified data, bounded waiters, static thumbnails,
cancellation and schema-checked stdio. These tests passed full cloud verification; no live
Telegram catalog/download or actual sticker rendering has been exercised.
The added thumbnail lifetime regressions retain the previous static/custom-stream
checks through the actual owned entry and exercise held queue/network/file-fsync,
four global jobs, lost callers/drain waiters, repeated cancellation, stop and the
actual deadline. Their dependency-backed cloud verification is pending.

## Account privacy and two-step verification

`privacy.get` and `privacy.set` work with Telegram's simple audience rules. The
plugin leaves custom exception lists to Telegram and checks the current rule
before a write. `two_factor.get` reads status, hint and recovery availability.
`two_factor.set` uses Telegram SRP and waits for recovery-email confirmation
when prompted. Password changes that require handling Telegram Passport data,
an existing pending email confirmation, or another password algorithm stay in
Telegram. [Privacy settings](https://core.telegram.org/api/privacy) · [Telegram SRP](https://core.telegram.org/api/srp) · [Passport encryption](https://core.telegram.org/passport/encryption)

Ghost mode suppresses read receipts, typing, and the explicit mention and reaction
read actions. With API 1.17, enabling it reports `offline=true` once through
`account.updateStatus`. Starting or reconnecting a signed-in account reapplies
the setting. Turning it off simply resumes activity. Telegram controls its own
visibility and may show you briefly online after you send a message. The app
shows that limitation while ghost mode is active.
[Telegram FAQ](https://telegram.org/faq#q-who-can-see-me-online) · [Telegram status RPC](https://core.telegram.org/method/account.updateStatus)

## Remaining method groups

The API1.11 registry contains130 methods:127 core-to-plugin methods and three host services. The verified baseline covers101/127 after full cloud run47190285632, paired with App126/API1.11/schema16. The table lists follow-ups from that baseline and includes later verified or in-progress features. This includes only bounded ADR0071 self-only whole-chat clearing, ADR0070 private-invite joining and prior verified feature subsets; broader group types/photo formats remain unfinished. Counts and synthetic acceptance do not establish whole-app or real-account readiness. [Method registry](../../schemas/methods/registry.json)

| Follow-up group | Pending methods |
| --- | --- |
| Message extras | `messages.transcribe` |
| Reactions | `reactions.paid`, `reactions.paid_balance`, `reactions.effect` |
| Bots | `bots.press_button` |
| Chat settings and folders | `chats.leave`, `chats.reorder_pinned`, `folders.set_rules` |
| Contacts, profile, privacy and sessions | `profile.update`, `stories.list`, `ghost.apply`, `account.sign_out` |

## Verification boundary

### Original full ordinary sticker clips (verified native 71)

Existing `stickers.clip({account_id,sticker_id})` returns a nonempty private path
under `stickers.play`, with the existing 60-second timeout. Resolve only the
original issued d reference before the first await. Main Document identity,
access hash, file reference, DC, MIME and size stay fixed; static stickers refuse
before self lookup, queue or filesystem IO. No raw ID, reference refresh, History
lookup, premium effect or automatic retry is used. Native retrieval does not
validate a playable container or render TGS; the App independently validates WebM
before decoder/session adoption.

Reuse the account DownloadQueue and FD-checked atomic cache publisher. One actual
clip/account and four/plugin remain occupied through actual queue, native transfer
and threaded fsync settlement. Lost callers and cancelled drain waiters cannot
detach actual work or free its lane. Fresh full GetMe before/after retrieval and
the original account/client/catalog/public epoch/capability/run checks protect
final Path adoption; favorite/manage revocation also defeats pending publication.
Stop/reconnect/auth recovery invalidate the original clip work; stop disconnects
and drains its retained tasks.

Cloud run46529385108 passed focused native TL/custom-stream and SDK capability,
static/size/stale-reference refusals, held queue and file-fsync epoch revocation,
four retained actual jobs, caller loss, cancellation-resistant timeout and stop
drain. Native WebKit additionally proved genuine VP9 alpha pixels/play/seek/loop/Close; this does not claim GUI TGS animation.

### Explicit ordinary pack search (candidate native 70)

Existing `stickers.search({account_id,query,limit?})` returns PacksResult under its
actual `stickers.search` capability. Base `stickers` is not an invented extra gate.
Query is nonempty literal valid UTF-8 up to8192 bytes, never trimmed/normalized;
omitted/null limit defaults200, explicit integer1..200 only. One native
SearchStickerSetsRequest(q=literal,hash=0,exclude_featured=False) reads PACKS, not
SearchStickers/GetStickers, emoji suggestions or documents. No native limit,
cursor/offset/total or completeness promise is fabricated.

All four actual Covered/MultiCovered/FullCovered/NoCovered variants are validated
across the full native vector before the requested local prefix. Ordinary set
kind/identity, cover-document parent links/duplicates, full count/emoji/keyword
associations, aggregate4096 work, raw/native and projected192KiB budgets are checked
before public commit. Unknown, NotModified, bad hidden suffix or budget failure
refuses whole. Covers stage privately for validation; only p set receipts enter the
account Catalog. Installed observations come from actual installed_date. Preview,
send and management still require a deliberate exact full pack-detail read.

Search shares the existing actual pack-read one-account/four-plugin pool, captured
original Account/client/Catalog/public epoch/method caps/known self/query. Fresh
full GetMe and original controls surround RPC and final Batch commit; no old-self
cache healing, raw-ID repair, automatic retry, filesystem/network download or
source relabeling. Active collection mutations block new searches and revoke held
queries. Shielded actual reads keep their lane through caller loss, deadline,
stop/disconnect and cancellation-resistant native settlement, including a lost drain
waiter. Existing installed/detail methods keep their own method-specific gates.

Actual TL codecs/SDK schema tests cover literal query/False/hash0/defaults, all
covered variants, whole-response suffix/identity/work/budget refusal, p-only output,
search-only capability, exact p->full detail->explicit preview/send/manage without
Recent/Favorites, cached self, real mutation revocation, shared four held reads and
stop/deadline settlement. Local checks are AST/source only; Actions verifies runtime.
[Native pack search](https://core.telegram.org/method/messages.searchStickerSets)

### Ordinary pack management (candidate native 69)

The existing `stickers.install({account_id,pack_id,installed})` uses `stickers.manage`
and returns target-only Empty. `true` issues at most one exact
InstallStickerSet(original InputStickerSetID, archived=False); `false` issues at most
one UninstallStickerSet, never archive/inverse toggle. A fresh exact full pack may
attest a no-op. Installation accepts both real Success and Archive results: Telegram
may archive older installed packs. This result cannot list affected packs and never
claims no other change. Removal needs exact native BoolTrue. Full hash-zero exact
pack pre/post validation confirms the target's installed_date observation; install
also requires nonarchived. Absence from GetAllStickers cannot prove removal.

The original issued p is resolved before the first await; raw numeric IDs, names,
URLs, reference repair and retries are unsupported. Known original self is checked
with full fresh GetMe. Every write owns a finite shared negative writer record:
one per account and four per plugin across favorite/send/install. Existing real
method pools/tasks remain separate and retained. Admission performs all fallible
validation before reservation and public invalidation. Busy consumes no receipt.
Install/favorite mutation rotate the public Catalog epoch and clear its receipt
map while preserving hard lifecycle liveness, nonce and monotonic issuance sequence.
Their own writer retains only its captured private TL reference and genuine active
record; it ignores its own public revocation, never owner/run/caps/self/stop loss.

All public Recent/Favorite/Pack/Batch/thumbnail paths capture their epoch before
awaiting and check it before reference commit, native/FS adoption and final return.
Old callbacks cannot re-publish after mutation. Private pre/post staging never
issues public receipts. New reads/thumbs refuse during an actual collection write.
Send shares cross-write exclusion but does not itself rotate public observations.
Caller loss, timeout and stop signal cancellation without releasing real lanes
until actual settlement; disconnected/revoked tasks are drained even when a waiter
is lost. Already-published private files are not invented cleanup permission.
After possible dispatch, malformed/lost acknowledgement, postread or control loss
is unknown/retry_safe:false unless a trusted definite refusal is proved. There is
no auto-unarchive, receipt replay, optimistic installed cache patch or auto-refresh.

Tests exercise actual pinned TL/SDK NDJSON, Success/Archive/Bool receipts, fresh
true/false no-ops, archive vs uninstall, exact p/self/prepost, all three cross-write
orderings, old read/Batch/thumb queue/download/fsync fences, four retained jobs,
lost callers/stop waiters/repeated cancellation and actual deadline settlement.
Only source/AST checks run locally; candidate verification remains in Actions.
[Install/archive semantics](https://core.telegram.org/api/stickers#installing-stickersets)


### Ordinary sticker sending (verified native 68)

`stickers.send` resolves only an original account Catalog document receipt before
its first await. It performs one `messages.SendMediaRequest` using that exact
`InputDocument` id/access hash/file reference, an empty message and an optional
bare same-destination reply. No file, upload, download, new document lookup or
reference refresh occurs. The constructor's random signed64 ID correlates this
attempt only; the frozen method has no `client_id`, and no replay guarantee is
inferred. Existing transport retries, flood sleep and automatic reconnect stay off.

The four existing optional gates now match §14.2 in the Rust/schema/generated SDK
registry: both quote fields need `quote_reply`, `silent` needs `send.silent`, and
`schedule_at` needs `send.schedule`. Non-null false/zero/empty values count as
present. This initial handler explicitly refuses all non-null silent/schedule/quote
options even when their capability is otherwise available; it never discards them.

DMs (including ordinary Saved Messages), basic groups, ordinary megagroups and
explicit ordinary forum topics are supported. Exact fresh channel/topic metadata
refuses min/foreign/monoforum targets, topicless forums and closed/hidden topics.
Broadcasts require an observed creator or actual `post_messages` admin right,
without forum routing. Bare replies are exact ordinary non-ephemeral messages in
that peer/topic. No linked-discussion/comment, saved subdialog or send-as fallback
is inferred. `InputPeerSelf` is replaced only by an actual full `get_me()` native
self observation converted with `allow_self=False`; the cached `input_peer=True`
fast path cannot prove fresh authentication.

One positive i32 ID must correlate to this attempt's `UpdateMessageID`; at most
one full outgoing message may match it. A short sent response or missing full
update uses one exact-ID readback. The actual full Message must confirm the exact
peer, ordinary original sticker document/MIME, topic and bare reply; broadcast
also requires observed `post`/`out`. Account self is independent of message sender:
absent sender stays observed absent (the locked Telethon broadcast model may
derive its own channel sender); exact-self users and same-destination channel
senders are preserved. Foreign sender, ephemeral/view-once content, ambiguity,
missing full data or failed postread never becomes an invented success.

One nonwaiting actual send lane per account and four jobs per plugin survive lost
callers. They hold no Catalog network lock. Full native self and original owner,
client, catalog, capabilities and readiness are checked around awaits. A fixed
60s registry deadline signals cancellation but retains the real job until actual
native settlement. Stop/reconnect/auth revoke the original work; stop disconnects
and drains actual tasks, including a lost drain waiter. Trusted native rejection
of the send may remain definite; unknown markers take precedence. Any possible
write followed by transport/cancel/timeout/control loss or failed confirmation is
`outcome:unknown,retry_safe:false`, without resending or fabricated rollback.

The pinned Telethon1.46/layer233 sources inspected are `SendMediaRequest`
(`0x0330e77f`), `InputMediaDocument` (`0xa8763ab5`), `InputReplyToMessage`
(`0x75c1ad70`) and full/short update constructors. Synthetic tests cover their
actual TL codecs, original document/peer/topic/reply confirmation, fresh-self
cache bypass, channel rights/sender forms, original control changes and actual
held job/deadline/stop drain. Real SDK NDJSON tests exercise the handler and all
four presence gates; both SDK gate tests and protocol parity are included.
These new tests require their cloud gate. No live account/send, App journal/UI
completion or real server delivery is claimed by this native-only slice.

### Candidate lookup and bounded contact editing

Lookup username returns an actual complete user Contact or sparse native
group/channel Conversation, never a fabricated DM/Dialog. Active aliases need
not equal the returned primary username. Literal labels remain native data;
unknown dialog flags/counters, photo paths and access hashes are not invented.
Phone lookup uses ResolvePhone only: privacy can prevent discovery, so an empty
result means not found or unavailable. The supplied number never fills a hidden
native phone. Neither lookup imports/adds contacts or emits cache/contact events.

The required at-most-one native phone attempt per three seconds is enforced
without a waiting queue or automatic retry. A bounded plugin-owned table stores
only account IDs and monotonic deadlines, survives SDK Account replacement on
stop/start, prunes expired entries and never evicts a live deadline. It contains
no phone numbers, credentials, storage leases or ownership grants.

Contact changes address an exact positive user ID and use a fresh full User
preflight under a nonwaiting per-user slot. Already-matching observed membership
and fields are no-ops. New contacts can be added by ID without a phone, using a
literal explicit or observed nonblank first name. Removal affects only the
address book, with no chat/history deletion. Existing-field edits preserve every
omitted native-required field only from an actually observed string. If a hidden
phone or omitted name cannot be preserved, the operation is unsupported BEFORE
mutation. Existing empty-name/phone clears likewise remain unsupported without
known-clear confirmation; this is not a claim of generic contact-edit parity.

One actual AddContact/DeleteContacts acknowledgement plus an exact full-user
post-read must confirm membership and the claimed changed/preserved fields.
The phone-sharing exception and private-note flags stay absent. No field is
copied optimistically from the request, and no contact/cache ACK is synthesized.
Malformed/lost reply, failed confirmation, caller loss or original-run loss after
a possible write is outcome_unknown/retry_safe:false, with no replay. These three
methods share four actual owned jobs and retain their slots through settlement
and stop drain. Native/schema/wire tests await the combined cloud gate; no new
App/UI contact management operation is claimed in this batch.

[Phone resolution](https://core.telegram.org/method/contacts.resolvePhone) ·
[Add contact](https://core.telegram.org/method/contacts.addContact).

### Candidate common chats and user blocking

Common chats returns one bounded native prefix (default 50, maximum 200), retaining
literal titles and actual group/channel metadata. Its frozen result has no cursor
or total: it is not a complete membership snapshot. No dialog is fabricated, and
unknown archive/pin/unread/posting state remains absent. Unavailable/partial or
duplicate native chat constructors refuse the whole result, without hydration.

Main blocklist pages preserve native order and use signed account/run/epoch-bound
offset cursors with a matching previous-row identity/date anchor in the same
native call. Short nonempty slices retain continuation; offset progress uses
actual rows. The local budget is 100 users per page, never silent result cropping.
Changed boundaries require pagination restart; there is no immutable server
snapshot claim. Native non-user blocked peers refuse the whole page because
Contact represents a user. UserEmpty supplies its real ID only. No avatar path,
access hash, photo download, story-list access or profile fanout is exposed.

Block/unblock uses a fresh addressed full profile, rejects self, permits available
user/bot identities and returns an unchanged-state no-op without a mutation.
Otherwise exactly one main-list Block/Unblock must return BoolTrue, followed by
an exact full-profile blocked-state confirmation. Lost/false/malformed response,
failed confirmation or original-run loss is outcome_unknown/retry_safe:false;
there is no automatic retry. Unknown/unavailable deleted-user state is refused,
not fabricated. No contact/profile/cache event is invented for the Empty result.

All three methods share four actual owned jobs; mutations also retain one
nonwaiting canonical-user slot through native settlement and confirmation.
Caller loss/run reset does not free actual held jobs. Own possible writes and
native blocked-peer updates invalidate pagination epochs, including unknown
mutation outcomes; raw events do not launch reads. SDK capability admission and
original public running/client/run/capability checks guard each real await.
These native/schema/wire tests await combined cloud verification; this candidate
does not add App operations or claim a new user-facing panel has shipped.

[Common chats](https://core.telegram.org/method/messages.getCommonChats) ·
[Blocklists](https://core.telegram.org/api/block).

### Candidate ordinary forum management

Only full ordinary supergroup forums are supported; basic/private/bot/monoforum
peers are rejected. Titles are nonblank and bounded to 128 UTF-8 bytes. Creation uses
the six real fallback colors. Edit accepts one explicit field at a time; closed
and General-only hidden are separate boolean actions. Native permission checks
distinguish creator/manage_topics, permitted ordinary creation/boost exemptions
and own-topic editing; message-pin rights alone do not permit topic pinning.

The native create call has one generated random_id, correlated through an exact
UpdateMessageID and same-channel TopicCreate service message. The returned Topic
comes from a full exact-ID native observation with real flags/counters, not from
fabricated service-message defaults. Frozen topics.create has no caller clientID:
another call is a new operation and may create a duplicate. No title matching,
automatic retry, restart replay or retry-safe claim is provided.

Edit/pin success, including an unchanged observation, requires canonical
topics.upsert with complete:false and a successful Empty object response
(including forward-compatible unknown object fields, never a non-object result).
Draft/ext are omitted; no complete snapshot, service-message import, receipt or
typing event is emitted. Lost response/post-read/metadata ACK or original-run
loss after a possible write reports outcome_unknown/retry_safe:false.

Actual owned tasks retain their four-job and canonical-forum slots after caller
cancellation until settlement or the 60-second deadline. Run invalidation does
not reset actual held counts. Stop invalidates the run, disconnects the pinned
client and drains owned mutation tasks; old replies never attach to a reconnect.

Positive full-width custom emoji IDs remain native optional fields, but reset 0
is explicitly unsupported before dispatch: frozen Topic null means unchanged
and cannot clear an old cached icon. General has a fixed special icon. Existing
color is immutable; a proper icon catalog/picker and known-clear observation
contract remain separate, without a raw-ID UI placeholder. This candidate and
its added native/schema/wire tests have not yet passed their combined cloud gate.
The tests depend on the companion SDK ACK shape validation, retaining
the SDK's existing four-ACK semaphore and public emitter signatures.

[Create](https://core.telegram.org/method/messages.createForumTopic) ·
[Edit](https://core.telegram.org/method/messages.editForumTopic) ·
[Pin](https://core.telegram.org/method/messages.updatePinnedForumTopic).

The tests inject a client factory, exercise the SDK through schema-checked stdio, and construct a real Telethon client with a fresh synthetic SQLite session offline. Fixtures isolate HOME, data and XDG paths and prohibit network connections. They cover account isolation, login and cancellation, reconnect, shutdown, sparse updates, peer and topic IDs, UTF-16, history boundaries, confirmation and redacted errors. Action regressions cover cross-chat mutation prevention, edit retries, forward correlation and flags, paged unpinning, activity scopes and draft clearing. Media regressions cover metadata, packed waveforms, static thumbnails, malicious filenames/peers, symlink rejection, atomic writes, cancelled transfers, cache eviction, byte limits and queued priorities. Real Telethon upload/download helpers are exercised with only their MTProto transport replaced; path validation and mutation/cancellation regressions exercise held local descriptors. The 72-test foundation/media/poll/ordinary-reaction baseline passed offline CI. Poll additions cover locked constructor serialization, sparse results, scoped opaque IDs, quiz/UTF-16 validation, create/vote/retract/close, unknown outcomes and live-account/topic isolation; they passed the baseline CI run. Reaction additions cover full/minimal/unknown snapshot semantics, literal emoji/custom IDs, full-set acknowledgement and explicit clearing, server continuations on short/empty pages, scoped cursor rejection and live topic/account isolation; those regressions passed the baseline CI. Unread additions cover locked offset/request serialization, oldest bounded slices without invented completion, group/bot/General topic identity, cross-account isolation, foreign/duplicate/unavailable rows, explicit completion and continuation, cancellation and redacted unknown failures; their dependency-backed CI is pending. Live account sign-in, server-side delivery and proxy connectivity still need a separately authorized smoke test.

Requests and flags were checked against the pinned 1.46.0 package source and Telegram's primary API descriptions: [forwarding](https://core.telegram.org/method/messages.forwardMessages), [edits](https://core.telegram.org/method/messages.editMessage), [pins](https://core.telegram.org/method/messages.updatePinnedMessage), [thread receipts](https://core.telegram.org/method/messages.readDiscussion), [drafts](https://core.telegram.org/method/messages.saveDraft). Forwarding lacks a client id in the frozen contract; an interrupted or incomplete confirmation remains ambiguous and must not be presented as safely retryable.

Uploads use public `upload_file` and explicit [sendMedia](https://core.telegram.org/method/messages.sendMedia) / [sendMultiMedia](https://core.telegram.org/method/messages.sendMultiMedia) requests. This preserves topic/spoiler fields that the pinned high-level convenience method does not expose. Uploaded bytes have no client id in the frozen `send_file`/`send_album` contract, so a lost send confirmation is ambiguous. Cancelling closes local descriptors; uploaded server-side temporary chunks may expire later. Photos use server-defined MIME; explicit MIME overrides require document mode. Voice notes require an explicit duration; waveform and duration on other outgoing types are rejected. No external encoder, metadata scanner, URL uploader or user-file cache path is used.

The API 1.2 `send.file.source_release: "on_success"` opt-in covers only a successful `messages.send_file` response. Its validated source descriptor is held through awaited upload/confirmation and closed by `local_file` before the result reaches SDK serialization; no source-reading task is detached. A wire regression checks closure at that serialization boundary. This promise does not turn errors, cancellation or a message event into permission to remove a source.

Poll constructors were checked byte-for-byte against the locked Telethon 1.46.0 wheel, SHA-256 `c56e55e4a1f95fde556fe13459a542fc758e8ba501c0bf76f2fc5d8409fa81cb`, whose `alltlobjects.py` declares **layer 233**. In this artifact `InputMediaPoll.correct_answers` contains integer indices and `Poll.hash` is required; earlier byte-array examples are incompatible. The primary descriptions of [polls](https://core.telegram.org/api/poll), [minimal results](https://core.telegram.org/constructor/pollResults), and [poll result refresh](https://core.telegram.org/method/messages.getPollResults) supplement that pinned source. No dependency pin or frozen schema was changed.

## Unread mentions

The paired methods support exact ordinary basic-group and megagroup peers. Full
matching entity validation excludes minimal/forbidden/foreign peers, migrated
basic groups, broadcast channels and monoforums, including whole-chat requests.
A topic requires the verified `channel.forum` flag; General is topic `1` and may
lack a message topic header. Private/bot-forum mention scopes are not claimed.
[Read-mentions scope](https://core.telegram.org/method/messages.readMentions)

Listing sends one locked-layer `GetUnreadMentionsRequest` with `offset_id=1`,
`add_offset=-limit`, explicit peer/topic and zero min/max ID bounds. It returns at
most 200 ascending unique IDs. Messages must belong to that scope and have the
incoming mention/media-unread flags; service mentions are allowed. An empty or
short/inexact batch is never described as a complete list, and the result has no
cursor or count. No counter/event is invented from returned IDs.
[Desktop's oldest-batch request](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_unread_things.cpp#L108-L139) ·
[Listing API](https://core.telegram.org/method/messages.getUnreadMentions)

Reading uses only direct `ReadMentionsRequest`, never a history/read-content or
reaction receipt helper. A real `AffectedHistory.offset=0` establishes completion.
Strictly decreasing positive offsets authorize same-scope continuation, bounded
to 128 total calls. Malformed, nondecreasing, still-positive-at-budget, cancelled
or failed dispatched operations remain unknown with no automatic replay or local
counter reset. The pinned Telethon convenience read helper can also issue a
history receipt and is deliberately not used.
[Affected-history continuation](https://core.telegram.org/constructor/messages.affectedHistory)

Both methods share a four-operation admission limit per account; excess calls are
refused before joining a queue. Writes serialize within that bounded admission,
and the 60-second total method deadline includes scope lookup and lock waiting.
A stopped account cannot authorize later work. `account.ghost=true` rejects
marking mentions read before a write and is rechecked before each continuation; a
mid-sequence ghost switch leaves the partial result unknown. Listing remains
available in ghost mode. API 1.17 advertises the bounded offline preference
described above. Native offline fixtures exercise the request and its response.


## Pinned-message pages

The frozen pins.list method uses the locked layer233 SearchRequest with the
pinned filter and an empty query. One page makes at most one bounded search
request, with no read receipt or cache mutation. At most four reads are admitted
per account run. Cursors bind account/chat/topic and the original client run;
restart invalidates old continuations. No page registry grows with usage.

Returned messages must be available, exact-scope and strictly descending past
the exclusive offset. Verified General topic scope supplies its omitted header.
A short/inexact sliced result retains continuation; count is never an exhaustion
proof. Full Messages, an actual empty slice or minimum positive message ID1 is
terminal. Unavailable/foreign/nonprogressing rows fail honestly. This plugin
addition passed [Verify46313636422](https://github.com/C0fuge/66640debf9f91471/actions/runs/46313636422)
at source5639acb/publicc4d3ad5; a matching application list/navigation surface
remains separate work. [Search](https://core.telegram.org/method/messages.search)
· [Pinned filter](https://core.telegram.org/constructor/inputMessagesFilterPinned).


## Read-only profiles

contacts.info requires the existing contacts.info capability and returns the
specified user's full card; profile.get requires profile and returns only the
authenticated client's own card. Both use the locked users.GetFullUserRequest.
User IDs retain their positive64-bit native range inside this adapter, while the
public/core ID remains an opaque string. The exact full-user and non-minimal
user identities must match the requested or independently captured self ID.

Names, optional phone/about, flags, common-chat count, valid birthday and observed
presence are projected without raw native extras or access hashes. A hidden
birthday year stays hidden, and an empty last-seen value does not manufacture a
hidden/long-ago status. Avatar paths are absent: this batch does not download
photos or substitute a native photo ID for a local path. No receipt, profile
mutation, event/upsert or cache write occurs.

At most four reads are admitted per original account/client connection. The
entire lookup/full read uses the registered60-second deadline; actual start,
reconnect attempt and stop invalidate older work. Selected results and auxiliary
vectors have explicit local bounds and fail honestly when exceeded. Invalid,
foreign or unavailable target data never becomes an empty successful profile.
These reads and matching App self/sender cards passed full run46324321750.
Profile editing and other contact-management controls remain separate work.
[Get full user](https://core.telegram.org/method/users.getFullUser) ·
[User full](https://core.telegram.org/constructor/userFull).


## Bounded native session authorizations (candidate)

`sessions.list` reads actual [logged-in authorizations](https://core.telegram.org/method/account.getAuthorizations),
not web login-widget tokens or MTProto transport connection IDs. Its full native
`Authorization` fields map literally: hash→signed 64-bit decimal id,
device_model→device, platform→platform, app_name→app, ip/country/region→the optional
location observations, native date_created/date_active→dates, decoded current and
official_app→booleans. Device/app version strings and api_id are not concatenated
into labels or exported through ext; secrets, auth keys and raw TL dictionaries
never become output. Unavailable dates stay absent; a decoded native zero date retains its actual
1970 epoch value. No current time is substituted. Incomplete/malformed/duplicate pages, anything other than exactly one
current session, more than256 sessions, fields over4096 UTF-8 bytes or projected
metadata over1MiB refuse the whole operation rather than truncate a list.

`sessions.terminate` without session_id (or with null) means **all other** sessions,
using the actual [auth.resetAuthorizations](https://core.telegram.org/method/auth.resetAuthorizations).
An explicit hash must be a canonical signed64 string and occur in a fresh full
list for this account; foreign/missing hashes refuse. Explicit current/zero
termination is unavailable before mutation. A fresh full preflight containing
only the current session permits a no-op for all-other termination; stale or
missing data never supplies that attestation. A selected other session uses one
[account.resetAuthorization](https://core.telegram.org/method/account.resetAuthorization).
Success requires native Bool True and an actual fresh full post-read confirming
target absence (or no other sessions) while the original current identity remains.
No automatic retry, web authorization termination, sign-out or session-file deletion
is performed. Telegram's native fresh-authorization restriction is a definite
refusal; no locally invented age window replaces server authority.

The official bulk-reset documentation requires re-registering an existing PUSH
device afterwards. This plugin registers no PUSH device/token, so there is no such
registration to restore and no invented registerDevice call or token is sent.
This does not promise desktop notifications or PUSH support.

The pair shares four nonwaiting actual owned jobs per account and one nonwaiting
mutation lane. Original SDK Account object, client/run marker, capability object
and actual self identity are checked across awaits; reconnect/stop invalidates
old work. Caller cancellation cannot release actual pending slots or the mutation
lane. Stop waits for real owned tasks after disconnect, and lost drain waiters do
not detach work. Each method has its frozen60-second coroutine deadline. A failure
after a possible write, incomplete ACK/post-read or obsolete original control is
unknown with retry_safe:false unless a genuine native definite refusal was received.
All implementation evidence comes from the locked Telethon1.46.0/layer233
constructors and the primary method/authorization descriptions above. Synthetic
unit and schema-checked SDK/NDJSON tests are source-prepared; cloud execution and
real server acceptance remain unverified. This is no App/UI completion claim.


## Personal bot commands and exact reply roots (candidate)

This accepted protocol slice adds exactly the frozen read-only `bots.commands` and
`replies.list`; it does not add App/UI operations, bot buttons, sending, joins,
read receipts, complete-sync events or Core cache writes.

A personal account reads commands from full `UserFull.bot_info` or the explicitly
requested group's `ChatFull`/`ChannelFull.bot_info`, following the
[primary bot-command description](https://core.telegram.org/api/bots/commands).
The similarly named [bots.getBotCommands](https://core.telegram.org/method/bots.getBotCommands)
is bot-only and is never used to query another bot. Resolve the exact positive
bot ID, require one full non-min bot User, then select exactly one observed BotInfo
for that bot in the actual full group context. An absent command vector stays
unknown/refused; an explicit empty vector is empty. A missing group entry never
falls back to the bot's private commands. Other private chats are unsupported.
Commands/descriptions retain literal content, without slash insertion or label
cleanup. Invalid/duplicate commands, vectors over128, text over4096 UTF-8 bytes,
auxiliary vectors over1024 or command DTOs over256KiB fail whole, never truncate.
The server supplies this personal client's visible context; no owner/admin or
language scope is invented from the optional chat ID.

For replies, `message_id` selects an actual addressed root. Primary explicitly
accepted refusal when a real header identifies another top/parent; no walking,
parent reinterpretation or silent child-as-root fallback occurs. An actual
ordinary forum topic-create service/root preserves its real topic. General=1,
bot-private forums and monoforum roots are not guessed. A changed root header in
the returned page also refuses even when ID/date/peer match the addressed root.

A broadcast post is mapped to its actual discussion group by
[messages.getDiscussionMessage](https://core.telegram.org/method/messages.getDiscussionMessage).
The documented last decreasing-ID message is used only after every returned row
is proved to share the actual linked group, with exact native source channel/post
correlation and a fresh addressed copy of that root. Arbitrary forwards, a global
minimum across peers and the broadcast post ID reused in the group are not routing
proofs. `thread_chat_id` and all Message.chat_id values retain the real discussion
peer; ordinary thread-root IDs are never injected into Message.topic_id.

[messages.getReplies](https://core.telegram.org/method/messages.getReplies) reads
newest first with exclusive offset_id, zero add_offset/min_id/max_id/hash and at
most min(requestedLimit,100) rows. Every row must be an actual root or matching
reply in that peer, with strict decreasing IDs, valid root/topic headers and safe
existing DTO projection. Empty/minimal/foreign/contradictory/unmappable records,
NotModified, excessive auxiliary metadata or approximately2MiB projected pages
fail whole before issuing continuation; bounded JSON room is reserved for its
fixed-length cursor. Nonempty short/count-equal/inexact slices continue; count is
never invented or treated as remaining history. Full Messages or a validated
empty native query can end visible results, not complete persistent coverage.
See [native pagination semantics](https://core.telegram.org/api/offsets) and
[actual discussion routing](https://core.telegram.org/api/discussion).

The pair shares four nonwaiting actual owned jobs/account. Original SDK Account,
client/run/capabilities and known actual self identity remain bound across awaits,
stop and reconnect. Caller loss/native cancellation does not release a held job;
actual drain retains it through settlement. Frozen60s/120s deadlines cover all
work; post-await checks refuse late success even if native work ignored the
cancellation until it actually returned. Read failures have no mutation-unknown
marker. HMAC-protected opaque metadata cursors bind source/root/actual peer/self/
run/offset with a fixed original five-minute expiry, at most128 live entries and
no live eviction or fresh-root adoption. No cursor contains an access hash, file
path or later mutation permission. Tests use pinned1.46.0/layer233 TL byte codecs,
real held coroutines and schema-checked SDK/NDJSON; only source validation has run
for this candidate. No native/server/App/UI readiness is claimed before its gate.

## Original-owned readers and addressed translation (candidate)

`messages.seen_by` freshly addresses one full ordinary message in the exact
requested peer. Basic-group/private IDs are account-wide in GetMessages, so its
actual returned peer must match too. Native `out=true` is required; absent native
from_id is accepted as outgoing observation, but an explicit sender must be the
actual original self user. No sender is invented. Service/empty/scheduled/saved/
quick-reply/rich-message and foreign/anonymous/channel-send-as scopes refuse.
Fresh full peer metadata confirms an ordinary basic group/megagroup, excluding
broadcasts, monoforums and known hidden-participant scopes. Then the actual
[getMessageReadParticipants](https://core.telegram.org/method/messages.getMessageReadParticipants)
vector supplies unique user IDs and observed dates. There is no names-hydration
fanout, receipt, read flag, total or cache/sync coverage claim. Unknown names stay
absent, and native zero read dates stay unknown rather than showing1970/now, as
in [Desktop's read-date display](https://github.com/telegramdesktop/tdesktop/blob/dev/Telegram/SourceFiles/api/api_who_reacted.cpp).
At most4096 actual rows/1MiB result are accepted, without truncation. A successful
empty vector is empty; malformed/oversized data and server age/group-size errors
fail the whole read. Dynamic server limits are not replaced with guessed50/seven
days or stale local membership counts.

For a genuine nonself/nonbot/nonservice private recipient, the same own-source
proof uses [getOutboxReadDate](https://core.telegram.org/method/messages.getOutboxReadDate)
and returns at most that exact recipient/date. Known private dates refuse before
the read; server privacy, not-read and age restrictions remain read failures,
never fabricated empty success. Current entitlements apply normally. The plugin
does not purchase Premium, change privacy or retry around those restrictions.

`messages.translate` reads a fresh exact ordinary message text/caption, then
uses [translateText](https://core.telegram.org/method/messages.translateText)
with precisely peer/id=[actualID], literal to_lang and no detached input text or
tone. Incoming/outgoing and private/basic-group/channel messages are supported.
The accepted language subset is exactly two lowercase ASCII letters: extended
BCP47 tags, case variants and unsupported forms refuse before native work, with
no ru-RU→ru or other coercion. Exactly one native TranslateResult/TextWithEntities
is required. Literal text and actual supported styles are preserved, including
astral UTF16 boundaries; unknown/malformed styles fail rather than silently
changing formatting. Empty observed translated text and actual plain entities[]
remain literal. Native does not return detected language, so from_language stays
absent. Text is bounded to256KiB UTF8 before UTF16 allocation,1024 entities and
1MiB whole result. No original formatting, language, translation fallback, AI
composer, paid method or Empty acknowledgement is fabricated.

Both methods repeat the actual addressed read before returning and refuse a
changed source incarnation/peer/topic/sender; translation also fences the exact
original text/entities. One shared nonwaiting four-job pool holds the original
SDK Account/client/run/capability object/self through every actual await and a
final self check. Actual tasks remain owned after caller cancellation; stop and
reconnect revoke original work, and stop drains the actual native settlement.
The registered60s deadline rejects late success even when native work ignored a
cancel until explicit release. Errors are sanitized ordinary read failures with
no write-outcome marker. No cache writes/events, automatic retry, bot lookups,
readHistory/readContents/metrics, joins, credentials or App/UI controls are added.

Tests include real pinned1.46.0/layer233 request/result byte roundtrips (including
the actual vector reader), SDK NDJSON/schema wire, privacy/foreign/unknown/zero
observations, source replacement and changed content, strict language/UTF16/
projection budgets and four actual held mixed reads with caller/drain loss,
real stop and cancellation-resistant deadline settlement. Only source/AST/static
constructor checks were performed locally; native64/120 remains conditional on
the full cloud gate and is not an App/UI completion claim.


### Ordinary favorite stickers (candidate native 66)

The unchanged frozen `stickers.favorites` pair uses the pinned layer233
[`messages.getFavedStickers`](https://core.telegram.org/method/messages.getFavedStickers)
and [`messages.faveSticker`](https://core.telegram.org/method/messages.faveSticker).
The fresh read always supplies hash=0 and accepts only a full FavedStickers;
NotModified is unavailable metadata, never an invented empty list. The complete
vector is bounded to 4096 strict ordinary Documents and a 192 KiB DTO projection;
emoji-to-document associations and retained-reference budgets are also checked.
Unknown formats, masks, custom emoji, duplicate/foreign association identities or
oversized collections refuse the whole result rather than silently filtering it.
Server order, observed emoji/dimensions/format/premium markers are retained. No
path, thumbnail path, raw access hash, file reference or invented favorite flag
is added to the frozen result.

A favorite write resolves only an issued original Catalog `d` receipt into its
immutable retained Document. A recent-sticker receipt works without an implicit
favorites UI read: the connected supervisor already bound the catalog to the
observed current self. Raw document IDs, pack receipts, foreign/expired/evicted
receipts, changed original identity and unestablished self cannot become write
authority. No file-reference refresh, pack lookup, sending or media IO is used.
Fresh full pre/post observations compare the actual Document ID and access hash,
not opaque receipt strings; changed file_reference bytes may issue a different
receipt for the same observed document. Even an observed Add/Remove no-op still
performs exactly one FaveSticker(unfave=not favorite), requires actual BoolTrue,
and requires the fresh postread to attest the desired membership. Ordinary
favoriting uses existing account entitlement; no purchase, subscription change,
premium-send control or guessed premium restriction is introduced.

The pair has four nonwaiting actual jobs per account and one nonwaiting account
write lane. It does not enter the old catalog 16-waiter network lock. Each job
retains the original Account/client/run/capability object/Catalog/self, checks
control after every await and uses the frozen 60 s whole-method deadline. Caller
loss signals cancellation without dropping the actual task or write guard.
Stop/reconnect/auth recovery revokes old references and late catalog Batch
commits; stop disconnects and drains actual settlement. Internal write pre/post
projection uses private bounded staging without issuing public references or
evicting the addressed receipt. Native definite rejection is sanitized; ambiguous
result, False/unexpected acknowledgement, lost postread/control or cancellation
after possible dispatch carries outcome_unknown/retry_safe:false. No auto retry.

`tests/sticker_favorites_native.py` uses actual pinned TL request/result/Bool
codecs. `test_sticker_favorites.py` covers full/no-op/empty/refusal/unknown results,
reference replacement, actual four held mixed jobs, lost caller/drain waiter,
cancellation-resistant native settlement, actual stop drain, legacy late Batch
revocation and real SDK/NDJSON/schema wire. Old catalog/static-thumb regressions
remain. These files have source/syntax checks only locally; native 66 and any
paired App/UI readiness remain conditional on the exact combined cloud gate.


### Read-only Telegram folder definitions (candidate native 67)

The unchanged `folders.list(AccountParams)->FoldersListResult` handler uses one
pinned layer 233 [GetDialogFilters](https://core.telegram.org/method/messages.getDialogFilters)
request (0xefd48c89) and the actual messages.DialogFilters result (0x2ad93719).
Only full DialogFilter (0xaa472651), DialogFilterChatlist (0x96537bd7) and
DialogFilterDefault (0x363293ae) constructors are represented. All definitions are
validated before returning a result, bounded to 128 definitions, 4096 peers in each
native/output vector, 16384 aggregate native peer references and 1 MiB encoded DTO.
Native order/position is preserved. Absent Default stays absent: no synthetic remote
Inbox or Archive folder is emitted. The observed Default alone becomes id 0,
kind default, matching telegram, empty literal title, known false sharing and no
rules/members. Ordinary custom folders are known not shared; chatlist sharing stays
explicit JSON null, even when has_my_invites is true. Exported links do not prove
joined/read-only or editing permission.

Include and pin peers are unioned without losing the separate native pin order;
exclusions stay explicit for the accepted exclusion-first Telegram matcher. Only
the existing five include categories and three exclude flags are mapped. No
contact/mute/read/archive membership facts are inferred or fetched. InputPeerSelf
uses the original current self observation, never a guessed account ID; user,
chat and channel IDs are exact marked identities with no access hashes in output.
Unsupported peer forms or unknown native filter constructors refuse the whole
read instead of hydration, filtering or fallback. Literal bounded titles accept
empty formatting or custom-emoji-only entities with validated UTF-16 boundaries;
unsupported formatting, especially a spoiler, refuses the whole result rather
than exposing hidden text. Presentation-only color/animation/tag metadata is
validated but not invented in an ext field or treated as a matching predicate.

Both effective per-instance `folders` and `folders.matching` capabilities require
the actual initialized core API major 1 / minor >=3. Older/invalid cores receive
neither and direct calls refuse before IO; the class capability map is not mutated.
API1.3 also enables folders.manage/edit; folders.rules stays unavailable. Same-major
compatibility for unrelated operations remains intact. Original Account/client/run,
immutable capability values and full self surround each await, with one actual job
per account and four per plugin, including reads and writes, and the frozen60s
deadline. Cancelled callers/native cancellation signals do not
release admission before actual settlement; stop revokes and drains original jobs.
The read emits no folders.synced event, receipt, cache update or automatic retry.

`tests/folders_native.py` supplies actual TL request/result codecs and isolated SDK
transport only. `test_folders.py` covers whole malformed suffixes, moved/absent/
duplicate Default, empty custom, chatlist semantic null, literal custom emoji and
spoiler refusal, exact large peer IDs, all collection/result bounds, original-run
changes, four held/lost callers/native cancellation/stop drain, and actual SDK
NDJSON API 1.2/1.3 gates with no unsolicited events. Local validation is source/AST
only; paired App/UI readiness requires its exact combined cloud gate.

### Original manual folder management (ADR0057)

Native, App and browser fixtures passed full [Verify46571820713](https://github.com/C0fuge/66640debf9f91471/actions/runs/46571820713), including pending/unknown remounts, explicit confirmation, complete membership preservation and old-API gating. No real-account mutation has been exercised.

Four frozen writes use one successful fresh folders.list raw snapshot, valid at
most60s and consumed by the next admitted read/write. A final complete native
fingerprint comparison precedes the only UpdateDialogFilter request; raw input
partitions, hashes, title entities, native flags, tags and unrelated order are
preserved. Default/reserved/shared/chatlist/dynamic/contradictory filters remain
protected. Membership is an explicit add/remove delta; exclusions are read-only,
missing local members are retained, and removing the last member requires delete.
New plain titles use a conservative12 UTF-16-unit local bound; title edit clears
only its title entities. Delete removes only the filter, never chats or history.

Creation uses Desktop's smallest unused int32 ID>=2 across the complete vector.
Only create/add require currently observed app-config limits and fresh self tier;
missing/invalid limits refuse growth, while rename/delete/removal remain usable.
Literal True plus exact targeted full readback and unchanged unrelated definitions
are required for acknowledgement. Lost/false/malformed/unconfirmed outcomes are
unknown/retry_safe:false; no optimistic cache update, rollback, event or replay.
This is the standard Desktop read-then-upsert model, with NO server CAS or atomic
new-ID reservation: another client can race an edit or allocate the same new ID.
Preflight/readback detect some races, not all lost updates or ID collisions.


### Scheduled queue management (ADR0055)

`scheduled.list`, `scheduled.edit`, `scheduled.delete`, and `scheduled.send_now`
manage existing chat-wide queues. Lists are complete or fail (128 rows or 1 MiB),
with two strict booleans in `Message.ext.telegram`. `scheduled_manageable` grants
delete and send now for ordinary outgoing text or media. `scheduled_editable`
grants edits to supported text, including formatted text and link previews.
Attachment edits and special, grouped, business, repeat, and online-only rows
stay protected. One native original snapshot per account lasts at most five
minutes. A new list revokes the old one even on failure. One write consumes the
view and compares an exact scheduled preflight against its immutable original TL
row. A concurrent external change after preflight remains possible.

Editing always sends a concrete future `schedule_date`, including the original
date for a text-only change. A date-only edit must preserve the exact text,
formatting, preview and its placement. It keeps preview generation disabled when
the observed queue entry has a URL entity and no preview. Text replacement drops
prior formatting and uses Telegram's default link preview settings. A returned
automatic preview must match a detected URL in the replacement text. Each
operation sends at most one mutation, with scheduled-only exact readback. A send
confirmation requires the actual aligned scheduled/real ID removal association;
queue disappearance alone is unknown. Unconfirmed/lost mutations are never retried
or replayed. Native queue results/events never emit ordinary History updates.
One retained actual job/account and four/plugin keep capacity through caller loss;
stop/reconnect revoke the original view and stop drains actual work.

### Original group title and description (ADR0058)

Native, App and browser fixtures passed full [Verify46583887140](https://github.com/C0fuge/66640debf9f91471/actions/runs/46583887140), including exact service-title evidence, original ownership, actual shutdown drain, field confirmations and retained unknown outcomes. New EN/RU375 captures and text/control geometry were checked. No real-account mutation has been exercised.

`group.edit_title` and `group.edit_about` share `group.edit`; no photo, creation,
participant or permission writer is enabled by this capability. Existing chats.get
adds fresh concrete title/about and ext.telegram.group_metadata only after one
exact matching full ChatFull/ChannelFull plus full Chat/Channel observation.
Failed metadata subreads preserve independently observed chat flags/notification
settings without claiming an empty description. Creator or explicit current admin
change_info is the supported subset; ordinary-member/default/boost exceptions stay
read-only, and topics/DMs/left/migrated/min/forbidden/gigagroup/monoforum targets
cannot be edited. About="" clears a known description; null is not a setter input.

Reads and both setters share the existing chat-settings pool, account lane and
sync_lock with flag/notification/timer work. Every admitted operation revokes the
private original metadata view. A setter consumes the original60s snapshot and
requires identical title/about and peer/rights before its single native request.
Title requires bounded actual rich Updates/UpdatesCombined with exact target
evidence; description requires literal True. A new complete read must confirm the
desired field and unchanged counterpart. Updates are never ingested by this route
and requested values never update a local cache. Unconfirmed possible dispatch is
unknown/retry_safe:false with no retry/replay/rollback; not-modified is a refusal.
There is no server CAS: another client can race the preflight or write.
Input limits128 title/255 about UTF-16 units and envelope/vector limits are local
supported bounds, not asserted Telegram maxima. Full self, original client/run,
immutable capabilities/handshake and actual slots survive canceled callers until
settlement; stop invalidates and drains the shared jobs.


Slow-mode native, App and browser fixtures passed full [Verify46590873835](https://github.com/C0fuge/66640debf9f91471/actions/runs/46590873835), including known Off, advertised intervals, original-owner/rights proof, shared actual job lifetime and retained uncertain outcomes. EN/RU375 captures and the corrected close label were inspected. No real-account slow-mode change has been exercised.


### Original one-contact group invitation (ADR0063 verified)

Native87 implements 87 native handlers against the 121-method API1.4 registry.
Paired App100 passed full [Verify46708956278](https://github.com/C0fuge/66640debf9f91471/actions/runs/46708956278);
new English desktop and EN/RU375 invitation captures were inspected.
`members.preview_invite` is a pure exact group/contact pair read under the new
boolean `members.invite.preview`, additionally requiring `contacts.list`,
`members`, `members.invite` and actual initialized API major1/minor>=4. Old
peers retain unrelated features. The frozen `members.invite` accepts only one
canonical original user ID and returns exactly its failed-user list.

The same four-slot settings pool/account lane and sync lock own contacts reads,
preview and addition. Every admitted operation consumes all five group proof
families before replacement; the combined live registry remains bounded at64.
Proof expiry starts at read admission and cannot be renewed by preflight. Caller
loss and stop retain actual admission until native settlement. No contacts or
conversation event/cache is written by these methods.

Fresh self/user hashes, complete contact and blocked facts, an exact ordinary
basic/private unlinked supergroup Full, creator/invite-users authority, full basic
roster or exact targeted supergroup absence, and globally empty pending importers
are required. Full invite bearer fields are discarded. Existing default-rights
receive evidence is preserved, including mixed/legacy forms; no rights are edited.
One AddChatUser(fwd_limit=0) or InviteToChannel(users=[one]) attempt requires pinned
InvitedUsers, coherent rich Updates, one exact self-sent add-user service witness
and genuine ordinary-member readback. A strict one-user missing entry is refusal;
unsupported/lost/contradictory post-dispatch evidence remains unknown and cannot
retry automatically. No link fallback, request approval, raw Update ingestion or
optimistic membership exists. No real-account acceptance is claimed.


### Original ordinary-member ban and pure unban (verified native89)

ADR0064 adds the explicit API1.5 `members.preview_ban` pure read and implements
frozen `members.ban` without changing its signature or empty result. Only exact
private unlinked ordinary supergroups, including forum parents, qualify. Fresh
self/group/user and both targeted participant reads establish original identity,
creator or ban-users authority and one exact state. Member-list pages remain
observations. Ordinary constructed rights cannot supply receive provenance.

The native request is exactly one `channels.EditBannedRequest`: mask1/date0 for
an ordinary member, or mask0/date0 for an existing pure mask1/date0 ban. The
caller may omit `until` or pass literal null; every timestamp and extra raw field
is refused. There is no finite ban, partial-rights reset, admin demotion, basic-
group removal, invitation, reinvitation, cache write, event ingestion or retry.
The paired proof consumes one slot in the existing eight-family combined64 budget;
all existing settings admissions invalidate it. The original preview admission
starts the60s expiry, while existing four actual settings jobs and account
sync_lock remain held until settlement after caller loss or shutdown.

Success needs one exact rich target participant transition and a new targeted
readback plus independent preservation reads. Unban confirms left/absent, never
rejoining. Missing, normalized, contradictory or lost evidence after dispatch is
permanently unknown with retry_safe:false. There is no server CAS or rollback;
concurrent administrator changes can still race. Source fixtures cross the
pinned production RPC receive decoder, including negative raw masks/dates. This
passed full [Verify46730722125](https://github.com/C0fuge/66640debf9f91471/actions/runs/46730722125):
native89/122 and paired App102/API1.5. New English desktop/375 and Russian375
captures were inspected. No real-account test ran.


### Original selected-user administrator changes (verified native91, API1.6)

ADR0065 adds pure `members.preview_admin` and implements the existing frozen
`members.set_admin` setter. All three literal boolean capabilities (`members`,
`members.admin`, `members.admin.preview`), the actual API1.6 InitializeParams and
registered implementations are required. API1.5 retains its earlier features.
These handlers have no `chat.get` dependency and add no hidden getter fields.

Only an existing whole private unlinked ordinary supergroup or forum parent is
supported. A fresh full authenticated self, group Full, selected ordinary User
Full and separate self/target GetParticipant reads establish each original pair.
Creator authority or literal self add_admins/other plus whole-mask delegated
ceilings is required; even creators need target can_edit=true. Unknown masks,
missing receive provenance, unsupported target privileges, self/creator targets,
join requests, linked/community peers and unsupported roles remain read-only.

Promotion explicitly submits all eight fixed positive privilege switches plus
other=true (inherent administrator access). Editing takes a nonempty changed-key
patch of the eight switches and preserves the whole original mask and literal
rank. manage_topics is grantable only on the forum parent. Clearing the eight
switches retains other=true. Demotion separately sends mask0 and requires rank
absent; a present empty rank also prevents demotion. Any supplied raw rank, null
or unsupported rights form, extra property or equality edit is refused.

Every action consumes its original pair proof and all sibling authority. Seven
families, including live invite choices, share combined64 evidence with no live
eviction. The existing actual four/plugin nonwaiting pool, account sync_lock,
shutdown drain and original run/client/self/method/capability identity guards
remain held until settlement after caller loss. TTL60 starts at original preview
admission, covers lock wait/preflight/dispatch/confirmation and never renews.

One raw EditAdminRequest omits the rank flag. Success is literal native `{}` only
after exactly one actor/previous/new participant transition in bounded rich
Updates plus genuine targeted readback and all unedited original counterparts.
Unknown, normalized, copied or constructed admin masks cannot confirm. A demotion
readback must prove ordinary membership; absence is never success. Possible-effect
failures consume authority permanently and report outcome_unknown/retry_safe:false;
there is no retry, repair, rollback, event ingestion, cache/contact write or
optimistic membership update.

These comparisons detect some races; Telegram provides no server CAS or promise
against an intervening administrator edit being overwritten by a whole-mask write.
Native regression sources cover production receive decoding, strict raw params,
rights/rank/actor scope, ACK/readback contradictions, shared capacity, lifetime and
caller-loss retention. No local runtime/tests/builds or real-account actions were
performed locally. Full same-source [Verify46751386437](https://github.com/C0fuge/66640debf9f91471/actions/runs/46751386437) passed with paired App104/API1.6 and Telegram3005 tests. First new EN/RU review captures were inspected once. Real-account acceptance remains follow-up.


### Original selected join-request answers (verified native94, API1.7)

[ADR0066](../../docs/adr/0066-original-group-join-requests.md) adds an eighth
family to the same combined64 proof budget. Opaque page cursors and one selected
pair proof share that budget, the existing actual4 native slots, nonwaiting
account lane, sync_lock and shutdown drain. No live authority is evicted. Actual
API1.7 InitializeParams, compatible advertisement, all three registered methods,
both literal boolean capabilities and the original running connected account
are required. The feature has no chat.get or contacts.list dependency.

List is an aggregate pending observation. Each request uses requested=True with
no link/q/subscription flag. It advances from the last real date and original
InputUser ID/hash. Every nonempty page, including short pages, has one opaque
one-use continuation; only a genuine empty response exhausts it. A traversal is
bounded to256 rows/nine calls/eight nonempty pages and60 seconds from its original
admission. Wrong, expired, foreign, repeated or nonprogressing cursors fail.
Projection includes safe names/username, explicit bot/deleted flags, request date
and literal request bio, without phone, presence, ext or write authority.

Preview independently obtains complete current self/group/user, targeted actor
and target roles, an exact existing source invite and exhaustive aggregate,
link-pending and same-link joined scans. Each scan is limited to64 rows, pages32,
three calls and a genuine empty tail. Both action booleans are true only for the
whole private unlinked ordinary supergroup/forum-parent subset, creator or
coherent current invite_users administrator with received rights provenance,
ordinary nonself/nonbot/nondeleted/unblocked named requester, original supported
nonmembership, identical aggregate/link pending date/bio and no historical joined
row. Contact status may be false. Queues and join_request are expected here;
older invite/ban/admin gates retain their own exclusions. Required preview nulls
remain explicit. Unsupported observations are read-only; malformed/failed reads
are errors.

Only the current actor's already-existing permanent request-gated invite is
supported. Full's invite and a fresh GetExportedChatInvite must agree exactly on
link/owner/creation/configuration; usage/requested counters are validated but
never versions. Links stay inside detached native work. No invite is created,
changed, fetched as a URL or disclosed by this feature.

Answer consumes the exact original60-second pair proof, repeats every fresh
preflight and preservation comparison, and attempts ONE raw HideChatJoinRequest.
Approval sets the approved true flag; decline passes None so the bit is absent.
Production Telethon retries/reconnect/flood sleeping remain disabled. No bulk
answer, invitation, ban, rollback, event ingestion, cache/outbox/contact writes
or repair follows. Only exact-mutation typed Telegram denials prove refusal.

An exact bounded Updates/UpdatesCombined RPC response may have empty vectors;
Telegram promises no unique decline event. Contradictory optional participant
events fail. A valid ACK always requires genuinely new complete pending/source/
joined/membership/self/group/user observations. Approval additionally requires a
NEW same-link importer approved_by=self and ordinary target membership. Decline
requires absence from both pending scans and the joined scan plus continued
supported nonmembership. Disappearance or already-state errors alone never
confirm. Possible dispatch followed by malformed/lost ACK, failed/drifting
readback, ownership loss or expiry is permanently outcome_unknown with
retry_safe:false. Caller loss retains actual work until settlement.

Success acknowledges Telegram's response plus the specified observed post-state.
It does not prove sole causation against withdrawal/concurrent administrators,
another session of the same actor or identical same-second re-requests. Telegram
provides no request-incarnation token, CAS or isolation for this method.
Regression sources cover pinned serialization/receive provenance, bounds,
cursors, source/incarnation drift, both empty-ACK readbacks, unknown outcomes,
eight-family invalidation/capacity and actual lifetime/drain. Only AST/JSON/diff
source checks were performed locally. Focused Native/App reviews and root UI review
closed; full same-source [Verify46771803215](https://github.com/C0fuge/66640debf9f91471/actions/runs/46771803215) passed with paired App107/API1.7 and Telegram3299 tests.
First EN desktop and EN/RU375 form/review captures were inspected once. Real-account
acceptance remains follow-up.

## Original current group photo removal (verified native95, ADR0067)

[ADR0067](../../docs/adr/0067-original-group-photo-removal.md) adds a bounded
removal-only implementation on the existing `group.edit_photo` seam. The plugin
advertises `group.photo` only on a compatible actual API1.7 initialization with
both handlers registered. Existing `chats.get` shares its fresh full-group read
and at most one targeted current-self participant read; it projects only the
closed `ext.telegram.group_photo` kind/state/can_remove object. It never uses a
cached avatar path as current-photo evidence or publishes photo facts.

Only exact raw `account_id`/`chat_id` with path ABSENT can remove a photo.
`path:null` and extra keys remain refused before SDK decoding. Non-null paths
belong only to the separately authorized ADR0068 upload branch below; generic
path calls cannot obtain its source authority.
Direct typed callers must retain raw presence or use the canonical two-key form;
an optional-default DTO alone is ambiguous. A coherent received static Photo and
ChatPhoto pair, complete immutable decoded photo fields, original group/self/
role/received-rights/settings counterparts and fresh creator or coherent self
change_info authority are required. Empty pairs remain read-only; unsupported
video and static-subset forms never grant authority. Pending requests and
join-request mode do not independently exclude this operation.

The photo proof is the ninth family in the SAME combined64 budget, actual4
settings jobs, account lane, sync_lock, invalidation and settlement drain. Its
60-second lifetime starts at the original `chats.get` admission and includes
preflight, exactly one raw EditPhoto(InputChatPhotoEmpty), and fresh full self/
group/targeted-role readback. The registry remains600 seconds/progress=true;
this removal neither renews that lifetime nor emits fabricated upload progress.
There is no helper, upload/download, thumbnail/cache write, returned Updates
ingestion, fallback, repair or retry.

Success `{}` means Telegram acknowledged removal and a genuinely new complete
read showed both empty photo constructors with every original counterpart
preserved. Empty rich RPC ACK vectors are allowed; optional target/actor/photo
contradictions refuse confirmation. This is ACK plus observed post-state, without
server CAS, isolation, sole-causation or lost-update guarantees. Lost/malformed
ACK, deadline/owner loss or failed/drifting readback after possible dispatch stays
permanently `outcome_unknown`, `retry_safe:false`; later absence cannot upgrade it.

Pinned receive/serialization fixture sources cover raw omitted/null/path/extras,
all static size fields and presence distinctions, complete drift, role provenance,
empty and contradictory ACKs, full absence readback, both-direction invalidation,
capacity, original lifetime and actual caller-loss drain. Only AST/source and
diff checks were performed locally. Focused Native/App reviews and root UI review
closed; full same-source [Verify46789813386](https://github.com/C0fuge/66640debf9f91471/actions/runs/46789813386) passed with paired App109/API1.7 and Telegram3592 tests.
Six first EN/RU desktop/375 form/review captures were inspected once. Photo dialogs
use an always-visible portal across responsive layout; capacity invalidation
cancels the exact review revision without renewing the proof. This checkpoint
preceded the upload subset below; no real-account action was performed.


## Original static group photo set/replacement (verified native96, ADR0068)

[ADR0068](../../docs/adr/0068-original-group-photo-upload-replacement.md) adds
`group.preview_photo` and the Host service `sources.group_photo`. API1.8 and the
exact upload capability object are required. Raw omitted-path removal and its
original sixty-second proof remain unchanged; explicit null is refused. The
nonnull branch accepts exactly account_id/chat_id/path and never opens the path.
One callback is correlated to the actual original positive numeric parent and
connection/account interval. Preview metadata has both required null fields;
final bytes must match its original path, descriptor, context, canonical base64,
length and SHA256. Strict original JSON envelope/duplicate/byte admission runs
before generic decoding in Core and both SDKs.

Core fully reconstructs the exact immutable opaque RGB8 square PNG, 160..1024
pixels, at most1MiB, with the restricted IHDR/IDAT/IEND container. No crop,
re-encoding, alpha, JPEG, ancillary chunks or animation is accepted. Metadata-only
human review retains the original fixed600-second deadline. Final admission
reverifies the same selected source under the original storage generation, then
holds actual FD/storage/work ownership through durable claim/FULL Source, original
Native completion and all callback settlement, including caller loss.

Native performs fresh complete original peer/self/rights/settings/full-photo
checks before parts and again afterward. One fresh file ID, at most eight
sequential128KiB parts with exact true acknowledgements, exact MD5/InputFile and
one file-only edit are used without application retries or update ingestion.
Confirmation requires a strict coherent new-photo identity and genuinely fresh
full/compact readback preserving all original counterparts. No server CAS,
server-output byte equality, isolation or sole-causation guarantee is made.
Malformed/lost acknowledgement or uncertain final dispatch stays nonretryable;
a safe prefinal detail is emitted only after actual never-final work settles.

Shared16 retained-byte slots, original job/account/thread ownership and the same
ninth combined64 proof family remain in force. Claimed/consumed/uncertain sources,
bytes and charges stay retained; no source release, replay or retirement grant is
added. Only a genuinely unclaimed/unexposed Ready selection can be discarded with
actual closure proof. UI receipts persist across navigation/remounts in the live
client, without a new cold-start history API.

Focused foundation and reciprocal Native/App reviews plus root UI and concrete
fix reviews closed. Full same-source [Verify46892902406](https://github.com/C0fuge/66640debf9f91471/actions/runs/46892902406)
passed with App116/API1.8, Telegram3804, UI546 and SDK455 tests. Six first EN/RU
desktop/375 selected-image/set/replacement captures were inspected once. Other
image formats/group types and real-account acceptance remain follow-up.

## Original private-invite joining (ADR0070, verified native100/API1.10)

API1.10 adds the pure `group.preview_join_by_link` seam. The verified Native subset
reviews one original account and literal private ASCII invite. Only a genuine
expiring Peek for a private ordinary nonforum supergroup with a successful exact
Full read can retain a one-use proof. Supported Already reads are observations;
ID-less and other unsupported previews cannot authorize joining or adoption.

Final repeats the original self/Peek/Full observations, sends one raw layer233
`ImportChatInviteRequest`, requires `ChatInviteJoinResultOk` wrapping rich updates
with the original self-join service witness, then makes new self/Already/Full/
self-participant reads. Request-sent, WebView, missing witness, loss and drift stay
unknown and nonretryable. Original sender/read futures retain shared job/account
ownership through actual settlement. No helper, retry, own-update ingestion,
leave, repair or rollback is used. Joining shares the existing four settings jobs
and eleven-family combined64 proof/receipt ledger. Bearer input and native hashes
stay ephemeral and are excluded from receipts, diagnostics and canonical ext.

The complete Native/Host/Core/App/UI subset passed same-source
[Verify47039769266](https://github.com/C0fuge/66640debf9f91471/actions/runs/47039769266),
with App123/API1.10, UI580, SDK630 and Telegram4137 tests. Six FIRST EN/RU
desktop/375 captures were inspected once. Canonical reads issue no mutation proofs;
secret-bearing reviews expire on the original deadline or lifecycle loss even
while idle. Conditional absent-row adoption and pure original-row Open preserve
unknown/acknowledged receipts without repair. There is no server CAS or
sole-causation guarantee. Real-account acceptance remains follow-up.

## Original bounded self-only history clear (ADR0071, verified native101/API1.11)

The API1.11 opt-in `chat.clear:{revoke:false,review_profile:1}` profile uses an
original strict `chats.get` observation and one-use native proof/read lineage for
an ordinary human DM or active joined unmigrated basic group. The UI names the
original account, peer, whole-chat scope and latest positive message boundary B;
explicit unchecked consent precedes the destructive action. No channel, forum,
topic, Saved Messages, bot/service or revoke-for-everyone clear is authorized.
The frozen broad method remains unchanged; legacy peers cannot opt into this profile.

One original finite raw DeleteHistory chain uses the same peer/B/flags, at most128
requests and the original60-second deadline. Only genuine decreasing continuation
acknowledgements may continue; uncertain work is never retried. The final zero-offset
acknowledgement plus successful original canonical transaction advances the durable
watermark/generation and deletes ordinary cached messages through B. Later messages,
scheduled work, drafts, send receipts and downloaded/exported files remain. This is
not secure erase, remote rollback or deletion of other participants' copies.

Actual raw/supporting reads, sender/process workers, account lane, native4 slot,
thread/send fences and DB owners survive caller cancellation or transport loss until
actual settlement/drain. Unresolved ordinary/outbox/sticker/file sends veto clearing;
unmarked send errors and malformed success objects cannot release the original send
fence. Native/App twelve-family combined64 budgets retain pending/unknown receipts.
Unknown outcomes cannot claim an empty chat or offer retry/repair. Reset after event
loss discards old displayed projections and rejects their held results, without
clear/review/status RPCs. Original review authority expires autonomously.

Full [Verify47190285632](https://github.com/C0fuge/66640debf9f91471/actions/runs/47190285632)
passed UI608, SDK671, fake9, MAX278, Telegram4343 and required Rust/Clippy/conformance/
integration/browser/native WebKit/build gates, including the mandatory actual Native
SDK/MTProtoSender/Host unmarked-send test. Both executable archives were checked.
Six new EN/RU desktop/375 review/unknown surfaces were visually accepted once.
These synthetic checks do not verify real-account effects or whole-app readiness.
