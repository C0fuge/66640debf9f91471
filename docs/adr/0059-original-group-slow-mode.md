# ADR0059: original-owned supergroup slow mode

Accepted 2026-12-01 after one focused root review against verified main e8bf89b (App91/native82), full Verify46583887140. Implementation and combined runtime evidence remain pending.
Only frozen `group.set_slow_mode` plus one fresh App read and one explicit setter are proposed: candidate App93/native83. This ADR changes no schema, API version, method inventory or runtime-readiness claim.
Group creation/migration, member/default permission editing, boosts/exemptions, per-user send countdowns, photos, other group fields and other features remain outside this batch.

## Frozen seam and primary evidence

`schemas/methods/groups.json:103–113` and SDK `GroupSetSlowModeParams` require `{account_id,chat_id,seconds:integer>=0}`→Empty; gate `group.slow_mode`, timeout60s. `Conversation.slow_mode_seconds` already exists as an optional nullable nonnegative integer.
`docs/plugin-api.md` §11.17 requires an advertised capability choice, with0=off. `schemas/capabilities.json` already allows `group.slow_mode:{choices:[nonnegative unique integers]}`; no new capability/schema property is needed.
Pinned Telethon1.46.0/layer233 `pinned-api.tl:2962` and generated `functions/channels.py:1985` give channels.ToggleSlowModeRequest(InputChannel,seconds:int32)→Updates, constructor0xedd49ef0.
Saved official `sources/docs/channels.toggleSlowMode.md` identifies supergroups,0=off, user-account access and CHAT_ADMIN_REQUIRED/CHAT_NOT_MODIFIED/SECONDS_INVALID errors; it does not promise every nonnegative int32 is accepted.
[Pinned Desktop presets](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/peers/edit_peer_permissions_box.cpp#L229) are `[0,5,10,30,60,300,900,3600]`; the older seven-value plugin-api table is an example, not a normative enum or evidence against5. Advertise the actual supported eight-choice object; server validation remains final.
[Pinned permissions](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L801) permit ordinary megagroup permission editing for creator or BanUsers admin, excluding gigagroups; the [editor](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/peers/edit_peer_info_box.cpp#L1544) gates its permission dialog accordingly, and SaveSlowmodeSeconds sends the single ToggleSlowMode request at lines287–310.
[Pinned full-channel application](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_channel.cpp#L1427) applies slowmode_seconds.value_or_empty(), establishing absent optional interval→0 on a valid complete full-channel result. This does not make an absent/failed Full response off.
Private source copies/URLs/commit c263e5aaf90b30ae928c9d053296b569165cdc75 and SHA256 provenance are in `CH-notes/slow-mode-batch-20261201/primary/`; generated pinned files and saved method-doc hashes are recorded there. Do not copy private paths or source dumps into published artifacts.

## Exact peer and permission subset

Support only an existing same-account ordinary supergroup, including its whole forum parent: exact full tl.Channel, megagroup=true, broadcast=false, valid positive ID/access hash, min/left/gigagroup/monoforum=false, and exact matching tl.ChannelFull.id in messages.ChatFull.
Require exactly one matching target Channel in bounded auxiliary chats, correct marked ID/InputPeerChannel/InputChannel and original hash. Reject Chat/basic-group, DM/self/user/bot, forbidden/empty/min/left peers, broadcast channels, gigagroups, monoforums, unsupported classifications, local/foreign scopes and every non-null topicId.
Do not migrate a basic group, follow a migrated/linked peer, or silently retarget a topic to its parent. A current supergroup may have historical migrated_from metadata; that is not authority to address its old basic group.
Write authority is fresh creator==true OR a valid current ChatAdminRights.ban_users==true, with relevant TL flags strictly typed. Ordinary members, missing/malformed rights and other admin bits are read-only; change_info/manage_topics/post_messages/other do not substitute for ban_users.
Default/member permission dictionaries, participant counts, boost status and existing title/about can-edit booleans grant no slow-mode authority. This is a conservative supported subset; do not claim a complete Telegram permission model or infer the user's rate-limit exemption.

## Fresh observation and absence semantics

Reuse existing frozen `chats.get` and ADR0058's one targeted GetFullChannel/complete matching Channel snapshot; do not add another native getter or a second full-channel request in the same read. Existing settings/title/about observations remain independent and intact.
After a valid complete exact Full result, native slowmode_seconds absent→known0, explicit0→known0, and a strict nonnegative int32→that known interval. Reject bool-as-int/negative/out-of-range/malformed values as unknown for this field; do not silently clamp/coerce them.
`Channel.slowmode_enabled`, slowmode_next_send_date, a cached merged DB row and admin exemption are not substitutes for the full interval. Validate observed flag types but never derive seconds or an off state from a failed/foreign/partial Full response or a user's countdown.
For a supported full supergroup with known interval, return concrete `Conversation.slow_mode_seconds` plus exact `Conversation.ext.telegram.group_slow_mode={kind:"supergroup",can_set:boolean}`. The can-set predicate is independent of group_metadata.can_edit_title/can_edit_about.
Failed/unsupported/malformed slow-mode sub-observations omit this extension and interval from the fresh result, retain valid flags/settings/group metadata, and grant no proof. Do not erase a known cached interval with an invented0; App always interprets the direct fresh response, not a DB merge.
An observed nonnegative int32 outside the supported choice list remains a known current value; display it honestly and allow an authorized deliberate change to a supported choice. It does not become an extra accepted write choice or an automatic Off selection.
Native and App recognize exactly the advertised unique eight-choice list for this initial Telegram slice; missing/malformed/boolean-only capability choices leave the App selector unavailable (choices=[]/canSet=false/context=null), without fabricating a platform preset list.

## Original proof and shared actual lifetime

Extend the existing native chat-settings/group metadata work and detached full snapshot, never reconstruct native authority from Conversation/cache/renderer text. Bind slow-mode authority to original Account/client/work/run/handshake, immutable capability values/choice list, full authenticated self key(id,access_hash), exact peer/rights and observed interval.
All admitted chats.get, chats.set_flags, chats.set_auto_delete, group.edit_title, group.edit_about and group.set_slow_mode share one actual account lane and existing4/plugin pool+sync_lock. Each admission revokes/consumes the prior native original view, including failed replacement reads; a setter never silently issues a replacement when its view is missing.
App reuses the existing chat_flags Service's shared4 actual slots, nonwaiting account guard, whole-thread action lock and ownership checks. Existing refreshChatFlags/readGroupMetadata and both new operations revoke account metadata/slow-mode sibling proofs before replacing native authority; no second unsynchronized pool is permitted.
Combine metadata/slow-mode live proof capacity at≤64 entries, no live eviction. Proof type/operation, exact thread, original AccountStorageObservation/plugin/run/caps/handshake/full self and persisted conversation row id/created_at/kind are immutable; tokens from cache/another proof family/another account cannot authorize the setter.
Issue only from a valid fresh known interval and exact namespace/choice/permission observation. At capacity return null context/false canSet; no current-owner fallback or post-hoc rehydration. A read-only known value remains visible without a write token.
TTL60s starts at the ORIGINAL read start, not projection time; actual job deadline includes admission/lock wait/native preflight/readback and is clamped to proof expiry. Hold lane/thread lock/slot/storage binding until real settlement after caller cancellation; stop/reconnect/remove/recreate/self-id-or-hash/caps/version/storage loss invalidates and drains actual work.
Refreshes preserve drafts and pending/unknown receipts; they only replace authority. Existing flag/settings proof handling remains subject to its own original checks and must not accidentally borrow a slow-mode proof or permission predicate.

## One native request, typed acknowledgement and exact readback

Validate seconds before dispatch: exact integer excluding bool,0..2147483647 AND a member of the actual advertised eight choices. These choices come from the pinned official client; int32/collection limits are local/protocol bounds, not evidence that arbitrary seconds are supported.
Consume the original proof at admission. Immediately re-resolve/re-read the same full peer and compare original interval, title/about, exact peer constructor/id/hash/classification and creator/admin/right/liveness signature. Reject drift and a no-op before the only mutation; no stale overwrite or implicit extra action.
Send exactly one channels.ToggleSlowModeRequest(original InputChannel,seconds). Do not combine with default restriction/boost/other field writes, ingest returned raw Updates, fabricate messages, apply requested values locally, or retry inside the handler.
Accept only actual pinned rich tl.Updates/tl.UpdatesCombined with valid bounded vectors/date/sequences and target evidence: exactly matching full ordinary target Channel row or matching UpdateChannel with its exact positive raw channel ID. The Channel row carries no interval, so it cannot replace readback.
Use a slow-mode-appropriate target/envelope validator, not the title-action validator or a truthiness test. Reject duplicate/contradictory target rows/events, missing/foreign target evidence, Bool/dictionaries, UpdatesTooLong and short/unsupported envelopes as confirmation in this supported subset. Unrelated auxiliary entries grant no target authority.
After valid acknowledgement, one fresh exact GetFullChannel must show the requested NORMALIZED interval (including absent→0 for off) and unchanged original title/about, with the same supported peer identity/kind. Never infer success from slowmode_enabled or countdown alone, or issue a new write proof from this readback.
Trusted CHAT_ADMIN_REQUIRED/private/invalid-peer/SECONDS_INVALID responses are definite refusals. CHAT_NOT_MODIFIED is also a refusal requiring a fresh explicit review; cached/requested equality is not success. Consume proof even on refusal.
Possible-dispatch malformed/lost reply, unsupported acknowledgement, timeout/cancel/disconnect, original identity/lifecycle loss or failed/mismatched readback is outcome_unknown/retry_safe:false. No compensating mutation, replay, outbox, restart restoration or automatic retry; later reads never resolve an earlier uncertain attempt.
There is no server CAS: another client can change interval/metadata/rights after preflight. Readback detects some races; do not promise isolated mutation, lost-update protection or rollback. The route itself edits only the slow-mode field.

## Exact App boundary and small UI

```ts
type GroupSlowModeView={thread:Thread;context:string|null;title:string|null;seconds:number|null;
  choices:number[];canSet:boolean};
readGroupSlowMode({thread:Thread}):Promise<GroupSlowModeView>;
setGroupSlowMode({thread:Thread,context:string,seconds:number}):Promise<null>;
```

All fields required, topicId=null; seconds=null means unknown/unavailable and0 means known Off. Title is the same fresh exact full peer's literal title for target review, or null when unavailable; never substitute a cached label. Require direct fresh namespace(kind=supergroup), same conversation/row scope, fresh title and strict known interval before issuing a write proof; title/about cache or a defaulted0 cannot mint it.
Gate setter in UI/App/native on actual chat.get + group.slow_mode with the captured validated choices, enabled connected nonreconnecting account/running plugin, genuine method availability and all original-owner/row/run/capability/self proof checks. group.edit/change_info is not an extra requirement.
Keep existing local response bounds: full/ack≤1MiB, updates≤512, auxiliary chats/users≤256, literal title≤32KiB, App view≤128KiB and≤8 choices; refuse partial/malformed results without a partial proof. No member hydration, pagination, configuration fetch or clock/countdown inference is needed.
Extend the current group settings UI with an explicit fresh Read/Refresh, clearly labeled Off/5s/10s/30s/1m/5m/15m/1h selector and separate Save review showing original target and exact interval. The whole-supergroup/forum-parent scope must be understandable; never render raw IDs/proof tokens as labels.
Use existing chatSettingsWork account busy/invalidation across settings/title/about/slow-mode reads+writes. Preserve drafts on view invalidation; changing account/topic/filter/remount cannot move a review onto another target or permit duplicate pending work.
Extend the CoreClient-scoped group action receipt ledger for slow mode, retaining immutable target/field/seconds and unique attempt identity through A→B→A/remount. Bound combined group receipts64; evict only acknowledged/refused, never pending/unknown. At uncertain-capacity exhaustion visibly refuse further actions.
Pending disables account-affecting mutation controls. Acknowledged means native ack+exact readback; retain the receipt and require an explicit new read for another action. Keep earlier unknown records after refresh, and require the existing explicit separate-new-action acknowledgement when uncertainty exists; never relabel it as success or automatically resubmit.
Both transports mark setGroupSlowMode nonreplayable with outcomeUnknown/retrySafe:false after ambiguous possible dispatch. Read failures remain read failures. Preserve independent selected threads/topics, cached chat state, file/text drafts and existing settings/metadata receipts.

## Focused acceptance after review

Native/SDK fixtures: all8 actual choices including5 and0; invalid bool/custom/negative/overflow; complete Full absent/explicit0/positive/unlisted current vs failed/foreign/wrong constructor/id/duplicate/partial; independent known settings/title/about survive slow-field failure; exact forum parent, rejected topic/basic/broadcast/giga/mono/left/min/migrated retargets.
Rights fixtures: creator and explicit ban_users admin vs change_info-only/manage_topics/other/member/default/boost guesses; current rights/hash/interval/title/about drift; same-self-id changed hash; exact rich target acknowledgement vs truthy/short/foreign/malformed; normalized off readback, preserved counterpart and refusal/unknown with one request only.
App/UI/transport fixtures: null vs0, capability choices/proof type/capacity/expiry/original row replacement, ALL shared native-read/write lane paths and lost-caller drain/stop, no cache optimism/replay, immutable review target, pending/unknown ledger retention/capacity, deliberate new action after unknown, RU/EN375 keyboard/focus/Off/preset confirmation and preserved drafts.
After implementation review inspect the changed UI once and run one required combined same-source cloud Verify gate. This contract performs no implementation or local runtime/build/test/dependency/live-account work; API/schema/inventory remain unchanged until the accepted paired batch.
