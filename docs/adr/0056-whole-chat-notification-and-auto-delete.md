# ADR0056: whole-chat notification and auto-delete settings

Accepted by primary2026-12-01 on verifiedApp82/native75 main9e3cc5b. CandidateApp83/native76; API1.3/schema15 unchanged. No runtime/readiness claim from source.
Finite batch: extend existing native `chats.set_flags` and implement frozen `chats.set_auto_delete`.
Reuse existing native `chats.get` and App `refreshChatFlags`; add one App setter `setChatAutoDelete`.
Expected inventory delta if shipped: native 75→76, App 82→83; existing operations gain typed fields, no new frozen method/schema.

## Evidence and bounds

Pinned source root: `api-audit-2026-11-24/telegram/sources/` (relative to this note).
`pinned-api.tl` is Telethon 1.46.0/layer 233; provenance/hashes are in the audit README and provenance.json.
Exact generated classes: `telethon-1.46.0/telethon/tl/functions/account.py:1222,3537`, `functions/messages.py:10183`.
Official saved docs: `docs/account.getNotifySettings.md`, `docs/account.updateNotifySettings.md`, `docs/messages.setHistoryTTL.md`.
These establish user-account access, Bool/Updates acknowledgements, seconds, and server errors; they do not prove a forever sentinel, patch semantics, accepted TTL presets or a complete rights predicate.
Frozen `schemas/methods/chats.json`, `dto/conversation.json`, and plugin-api §§9.2/11.15 already contain the required method/DTO fields.
Current `telegram_plugin/chat_flags.py`/App `chat_flags.rs` only observe and prove pin/manual-unread/archive.

## Native notification read and write

Keep `chats.get` wire shape. Extend its existing exact ordinary-dialog observation, under the same account sync lock.
Validate exactly one matching Dialog and non-min User/Chat/Channel; reject local IDs, topics, monoforums and mismatched identities.
`account.GetNotifySettingsRequest(peer=InputNotifyPeer(resolved_input_peer))` → `PeerNotifySettings` is a targeted additional read, not an inventory scan.
Native mapping: `account.UpdateNotifySettingsRequest(peer=InputNotifyPeer(peer), settings=InputPeerNotifySettings(...))` → literal `True`.
Pre-read the full notification snapshot immediately before any mutation; re-resolve/revalidate the exact same account/chat.
Copy `show_previews`, `silent`, `stories_muted`, `stories_hide_sender` unchanged, preserving explicit false and inherited absence.
Map ios/android/other sound to input `sound` only if all three are structurally identical, including all absent; likewise the three story sounds → `stories_sound`.
Allow only pinned NotificationSoundDefault/None/Local(title,data)/Ringtone(id), retaining exact payloads; never use object identity as equality.
Refuse invalid, mixed, unrecognized or unrepresentable sound snapshots before mutation. This preserves the observed values whether input sound targets one device class or all of them.
This conservative full snapshot avoids relying on undocumented omitted-field patch behavior. It offers no server CAS: another client can race the read/write.
First slice: finite future UTC mute and explicit unmute; no forever or reset-to-inherited write. Do not equate signed-int maximum with forever.
Frozen combinations: absent/null mute fields = no change; `muted:true` plus finite future `mute_until` = timed mute; `muted:false` with absent/null end = unmute.
Reject end without `muted:true`, false plus a non-null end, past/out-of-int32 end, and true without end before any constituent flag write.
Telethon mute input is a UTC datetime; unmute is epoch datetime (wire int 0), not None/False, which omit its TL bit.
Gate every mute field, including false, on `chat.flags` AND `chat.mute`; explicitly document finite-only support and return NOT_SUPPORTED for forever before mutation.
Read projection: explicit future end → muted true + timestamp; explicit zero/expired end → muted false + the observed timestamp.
Absent peer mute end means inherited/default, not confirmed unmuted: return fresh mute fields unknown; do not infer effective category defaults.
Keep unknown/inherited distinct from explicit zero in the fresh App context (`muteState: unknown|inherited|explicit`); never derive it from a merged DB row.
After literal True, re-read exact settings, compare desired end, then acknowledged sparse observed upsert; an Empty result alone confirms no displayed value.

## Native auto-delete

Mapping: `messages.SetHistoryTTLRequest(peer=resolved_input_peer, period=seconds)` → a pinned Updates envelope; do not accept arbitrary truthy values.
Use the same exact-dialog observation and fresh entity rights before dispatch, and re-observe `Dialog.ttl_period` afterward.
Project known nonnegative TTL as `Conversation.auto_delete_seconds`; a complete ordinary Dialog with no ttl flag is the no-timer case (map to explicit 0).
Do not treat absence on a missing/foreign/invalid/partial result as zero; this full-result/off interpretation needs a dedicated fixture and documented adapter comment.
Validate seconds as an integer, excluding bool, 0..2147483647; zero means off. Do not advertise undocumented accepted presets as platform guarantees.
Conservative first slice: known current creator, or admin with `admin_rights.change_info == true`, on a joined active ordinary Chat/Channel.
Reject unknown rights, ordinary members, DM/self-chat, left/deactivated/migrated/min/unsupported peers before mutation; this is a supported subset, not Telegram's complete permissions model.
Do not use `Conversation.permissions`: it represents default member permissions. Global `auto_delete` capability is method support, not current-user permission.
Telegram remains authoritative: CHAT_ADMIN_REQUIRED → Forbidden; TTL_PERIOD_INVALID → InvalidParams; recheck rights immediately before write.
CHAT_NOT_MODIFIED is success only after a new matching TTL observation equals the requested seconds; otherwise preserve the error/uncertainty.
Expose capability `auto_delete:true` without a choices list until accepted choices have evidence; custom seconds remain subject to server validation.
For stronger narrowing, permit only off and an already observed positive TTL initially; do not silently claim this enables a timer from off.
After Updates acknowledgement, fresh exact TTL read + acknowledged sparse upsert are required; malformed/lost replies, failed confirmation or lost ingest acknowledgement are outcome unknown.

## App operations, proof and UI

Extend `refreshChatFlags` result with `muted:boolean|null`, `muteUntil:string|null`, `muteState`, `autoDeleteSeconds:number|null`; retain thread/sessionId/contextToken and current flags.
Extend `setChatFlag` with `flag:muted`: false takes no end; true requires finite `muteUntil`. Existing flags retain their exact boolean DTO shape.
Add `setChatAutoDelete({thread,sessionId,contextToken,seconds}) → null`; route only to frozen chats.set_auto_delete, gated independently by chat.get + auto_delete.
Reuse the current one-use 60-second proof/64-context bound, owner/plugin/run/handshake identity, persisted row id/created_at/kind and whole-thread action lock.
Bind proof to the fresh exact target and the observed settings fields; store inherited knowledge separately from a missing/failed observation. Native performs all final validation again.
Permit notification writes only after a successful full snapshot review, even if its mute end is inherited; no proof from cached values or a failed/partial read.
Consume proof on submit, revalidate lifecycle before/after dispatch and atomically before ingest; removed/recreated accounts/chats and replacement runs cannot authorize or confirm old work.
Extend guarded observed-field ingest for TTL and explicitly observed mute values; never apply requested values locally or let nullable merge rules falsely confirm clearing/inheritance.
Whole-chat controls only: reject non-null topicId in App and native; forum parent is whole forum, never quietly retarget a topic request.
Extend the existing preference panel with explicit finite mute duration/end and unmute, TTL seconds/off, and clear whole-chat labels; ordinary-member/unknown-rights limitations remain visible.
Keep target/field pending and unknown state across row recycling/remount/filtering; both transports classify new writes as non-replayable. Opening/reconnecting is not confirmation.
Success says acknowledged and requires explicit refresh for another proof; outcome unknown requires exact fresh review, never optimistic toggles, cached reloads or automatic retry.

## Focused acceptance batch

Native fixtures: full sound preservation/equal-vs-mixed variants, explicit false/zero vs omitted, inherited mute, timed mute/unmute, range/conflict prevalidation, Bool/Updates ack and exact post-read mismatch.
TTL fixtures: off/positive/absent complete dialog, stale/partial/foreign result, creator/admin vs unknown/member, server denials, not-modified confirmation and no unsupported default/preset claims.
App/transport fixtures: typed DTO/gates and counts, duplicate account/chat IDs, stale/consumed proof, row/account/run replacement, topic rejection, dispatch cancellation/lost ack, no replay or cache optimism.
Inspect changed desktop/mobile/keyboard panel once, then required compact CI report; no passing-suite reruns, live account mutation or broad parity audit is part of this design.

## Exact paired amendment

Native fresh Conversation.ext.telegram.chat_settings contains exact metadata
{mute_state:"unknown"|"inherited"|"explicit",can_set_mute:boolean,can_set_auto_delete:boolean}.
Only targeted successful full native settings observations can report inherited/
explicit; invalid/unavailable snapshots grant no mute write control. Mixed device
sounds are valid read-only observations, never a reason to drop known dialog flags.
Native rights classification uses current full entity, never default permissions.
App refreshChatFlags additionally returns REQUIRED canSetMute/canSetAutoDelete booleans
besides the4 settings fields above; old platforms without native metadata return
unknown/null settings and false controls, retaining their fresh existing flags.
Each proof captures fresh settings+classification; never cached merged knowledge.
Epoch milliseconds stay canonical signed decimal strings in App time fields;
native Timestamp remains RFC3339. TTL seconds are exact nonnegative int32 numbers.
Existing non-mute setChatFlag request shape is unchanged and rejects a supplied
muteUntil; muted:true requires finite concrete end; muted:false permits absent/null
end only. Loss of any genuine capability disables corresponding controls.
UI must not expose raw debug IDs or paths; durations/units/off are understandable.
Native set_flags validates ALL supplied fields/combinations before ANY constituent
write. Both setters have one attempt, exact observed confirmation, original self/
owner/run, finite actual job/admission lifetime, no automatic retry after unknown.
No claim of server CAS, inherited-default reset, forever or full Telegram rights.
Bounded custom TTL seconds are user input subject to explicit server validation;
no presets are advertised as guaranteed Telegram options.
