# ADR0057: original manual Telegram folder management
Accepted by primary2026-12-01 on verified main91a309e, App83/native76. Source implementation does not prove runtime readiness.
Candidate: four existing frozen native handlers (76→80), one fresh App view + four setters (83→88); API1.3/schema15 unchanged.
Scope: ordinary account-local manual folders; dynamic rules, folder ordering, sharing, chatlist links and cross-account hub folders remain deferred.

## Evidence and current mismatch
Frozen `schemas/methods/chats.json`: create{account_id,title,chat_ids,emoticon?,rules?}→{folder}; rename{account_id,folder_id,title?,emoticon?}, delete{account_id,folder_id}, set_chats{account_id,folder_id,add,remove}→{}.
Required gates: create/rename/delete `folders.manage`; set_chats `folders.edit`; additionally `folders` + `folders.matching` and negotiated major1/minor≥3 throughout. Keep `folders.rules` false.
Pinned Telethon1.46/layer233 `sources/pinned-api.tl:1392–1394,2732–2735` and generated functions/messages.py:11254 prove GetDialogFilters and UpdateDialogFilter(id,filter?)→Bool; absent filter deletes.
Saved official docs `api-audit-2026-11-24/telegram/sources/docs/messages.{getDialogFilters,updateDialogFilter}.md` establish user access/errors; they do not supply allocation/limits or CAS.
Bounded first-party supplement: Desktop commit c263e5aaf90b30ae928c9d053296b569165cdc75, downloaded into `manual-folder-primary-20261201/`; exact URLs/byte counts/SHA256 are in provenance.json.
[Desktop allocation](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/settings/sections/settings_folders.cpp#L642): lines642–650 start at1, increment and skip occupied IDs; lines704–725 show omitted-filter deletion. Never infer a256 ceiling or use count+2.
[Desktop limits](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/data/data_premium_limits.cpp#L51): lines51–77 select app-config folder/member limits by current premium state; 10/30 and100/200 are fallbacks, not fixed server guarantees.
[Title UI](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/boxes/filters/edit_filter_box.cpp#L68) uses12 field characters; this slice conservatively limits NEW titles to12 UTF-16 units, valid Unicode, non-whitespace; this is a local supported subset.
Current native folders.py projects include∪pin into Folder.chat_ids; cached App FolderSummary loses membership/rules and native title entities/color/title_noanimate. Existing cached context is reusable300s/revision-bound, never native mutation proof.
Current listFolderChats is a filtered/prefix200 local membership result with missing/unknown stats; it cannot provide a full editable membership roster or replacement set.

## Native original view, subset and preservation
Successful complete `folders.list` additionally anchors a private immutable raw definition vector + canonical full fingerprint, tags/order, original account/client/caps/self and60s expiry; no wire token/schema addition.
Use the established scheduled native-view pattern: one account view, consumed on mutation admission; never reconstruct it from DTO/cache, restore after refusal, or silently issue it inside a write.
App coordinates ALL native folder reads/writes through one account lane; any competing native list/refresh invalidates old App management proofs before dispatch. An ordinary cached read issues no management proof.
Native existing-target writes require an exact current tl.DialogFilter, positive canonical int32 ID≥2, custom/telegram/is_shared=false, and no category or exclude_muted/read/archived predicates.
Protect IDs0/1, DialogFilterDefault, UI-local Inbox/Archive/All, DialogFilterChatlist, shared/unknown-sharing and unknown constructors/semantics; has_my_invites never grants permission. Never retarget another account/platform.
Explicit exclusions and pins can exist on a manual folder; preserve all untouched references, vector order, access hashes, category/state bits, title entities, emoticon, color and title_noanimate.
Under one actual account lane/sync lock, recheck original identity and read the complete raw vector immediately before writing; compare the WHOLE original fingerprint, including unrelated filters/order/tags. Any difference refuses before dispatch.
Then copy the exact raw target and change only requested fields. Do not rebuild it from normalized Folder DTOs or require hydrating every existing peer; no missing-member dropping.
Rename: title absent/null preserves title+entities; a new title deliberately replaces text/entities with plain TextWithEntities(new,[]), retaining animation/color/other fields. Emoticon absent/null preserves; reject no-op combinations.
First App UI edits title only; native optional non-null emoticon remains bounded valid Unicode≤256B and subject to server validation. No formatting/color/pin editor is added.
Create: require nonempty explicit selected chats, absent/null/default-empty rules only; construct ordinary DialogFilter with empty pins/exclusions, false category/state flags, plain title, no invented presentation flags.
After the final complete read choose the smallest unused int32 ID≥2 across ALL observed constructors; require request.id==filter.id. Do not overwrite any observed ID or retry another ID after ambiguity.
For create/growth only: bounded help.GetAppConfig(hash=0)→full help.AppConfig plus current full self premium state; require exact finite positive integer values for applicable dialog_filters_limit_* and dialog_filters_chats_limit_* keys.
Count nondefault filters as in Desktop rows and unique include∪pin membership; enforce observed limits plus local bounds. Missing/malformed/not-modified/unbounded config refuses growth; rename/delete/removal do not depend on growth limits.
Pinned GetAppConfig/JSON constructors are at pinned-api.tl:1261–1268,1703–1704,2916 and saved docs/help.getAppConfig.md; cap config at1MiB/4096 entries, reject duplicate required keys, no recursive/unbounded parsing.
Keep existing local safety bounds128 definitions/4096 per vector/16384 total refs/1MiB native result; these are not Telegram quotas. Never truncate a definition to fit.
set_chats is a DELTA: unique/disjoint nonempty add/remove, ≤128 each locally; resolve additions as exact same-account current InputPeers, including genuine Self; reject topics/local/foreign/unsupported IDs.
Add appends only absent, nonpinned explicit peers; reject an addition already excluded rather than silently erase exclusions. Remove must name observed explicit refs and removes those refs from both include and pin vectors; exclusions remain unchanged.
Preserve surviving pin/include order and every unrelated excluded peer; no selection replacement semantics. Reject empty resulting manual membership before dispatch; last-chat removal requires explicit folder deletion.
Delete sends exactly UpdateDialogFilterRequest(id=original_id,filter=None); never leave chats, delete history, remove peers or call chatlists.LeaveChatlist.

## One attempt, acknowledgement, readback and unavoidable race
Exactly one UpdateDialogFilterRequest per admitted action; require literal True, not arbitrary truthy/Updates/BoolFalse. Definite trusted server rejection is refusal; malformed/lost/false reply or possible-dispatch failure is outcome unknown/retry_safe:false.
After True, one complete GetDialogFilters read supplies targeted exact-ID confirmation: create/rename/delta equals the intended full raw definition; delete is absent. Also compare untouched definitions, tags and surviving relative order.
Create uses the observed returned position; do not promise append position or call UpdateDialogFiltersOrder. For delete compare order with only that target removed.
Post-read mismatch/failure, lifecycle/deadline loss, malformed result or lost caller/confirmation is unknown; no compensating rollback, automatic retry or second write. Cache absence does not resolve an earlier unknown.
There is NO server CAS: another client can change any filter between pre-read and upsert; create can collide with a concurrently allocated ID and overwrite it. Preflight/readback detect some races, not atomic reservation or all lost updates.
Document that limitation explicitly; accept the ordinary Desktop read→upsert allocation model only without claiming collision-free creation, isolated mutation or preservation against concurrent other-client writes.
Original account object/client/run/capability identity + values/self guards surround every await and adoption; reconnect/removal/replacement/stop invalidates view and drains actual work after caller cancellation.
One actual job per account, ≤4 globally, finite60s INCLUDING admission/wait/preflight/readback; retain slot until actual settlement. No live eviction, restart restoration, outbox, hidden retry or raw update ingestion.

## Exact App boundary (new operations; all fields required)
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
New view explicitly calls frozen folders.list once; its proof stores full immutable returned definitions and native-view coordination epoch, NEVER the cache's reusable context/status. Protected/dynamic folders stay in ordinary read-only UI, outside manualFolders.
Members are the COMPLETE observed explicit include∪pin refs (including excluded refs marked excluded); missing cached peers remain title=null and removable by their own issued memberId. Keep unrelated exclusions internal in the full proof.
Member/choice IDs are opaque random per-proof identities mapping to exact original native chat IDs; never accept arbitrary chat IDs or use display titles/array indices as authority.
Choices use one original-owned cached transaction, query≤4KiB, ≤200 ordinary same-account chats and truthful choicesTruncated; store persisted row id/created_at/kind per choice and revalidate at admission. Prefix choices grant no roster-completeness claim.
ManualFolders≤128, full members≤4096 each/16384 aggregate, new titles≤12 UTF-16 units; management response≤256KiB INCLUDING actual opaque IDs. Refuse an oversized complete member view; never silently prefix members or issue a partial-edit proof.
Registry≤64 immutable original proofs/TTL60s/no live eviction; null context at capacity. Store original owner/plugin/run/handshake/caps/self, complete definitions, member/choice maps and local-row identities; no lazy current-owner fallback.
At admission validate exact operation/target/opaque identities, consume proof before dispatch and invalidate all account management siblings; one account action lock spans actual settlement. Stale/expired/replaced/consumed proof cannot authorize another write.
Full gates include native folders+matching, operation manage/edit, negotiated1.3, enabled connected nonreconnecting account + running plugin, original storage/lifecycle and genuinely available App method; UI and App both enforce, native rechecks.
Call only the four corresponding frozen methods; validate create's observed Folder result before acknowledging. Native Empty acknowledgements do not supply a new proof or local displayed values.
No requested-value upserts/cache optimism: writes leave definition cache untouched and require explicit guarded refreshChatFolders for subsequent display/proof. A success notice says acknowledged; a fresh view alone never clears an earlier unknown receipt.
Both transports classify all four setters as nonreplayable; malformed/timeout/disconnect after possible dispatch is outcomeUnknown/retrySafe:false. Keep pending/unknown per original account+folder (create per account) across remount/filter/account changes.

## Small UI and focused acceptance
Extend existing folder controls with Manage manual folders, explicit fresh Read/Refresh, title create/rename, delete review, and explicit add/remove deltas; show unavailable/excluded/pinned refs honestly without raw IDs, paths, hashes or tokens.
Show complete issued explicit members, bounded searched saved-chat choices and pending/acknowledged/unknown states; never use current folder search/prefix as the authoritative selected set. Preserve other member selections while filtering.
Keep existing read-only tabs, native order, cache labels and unknown/missing stats. Deletion refresh falls back ONLY the folder filter to Inbox; selected cross-platform threads, topic/chat selection and drafts stay separate/preserved.
Native fixtures: original fingerprint drift; include/pin partition and order; untouched exclusions/entities/color/flags; Self/int32 IDs; first-gap allocation; default/chatlist/shared rejection; config uncertainty/growth bounds; one True+exact readback vs unknown/refusal; held jobs/cancel/drain.
App/transport fixtures: cached context rejection, full issued member/choice identity and row replacement, duplicate/disjoint deltas, no prefix replacement/member dropping, original owner/run/caps/expiry/one-use, both-transport nonreplay and no optimistic cache update.
Inspect changed desktop/RU/EN375 keyboard/focus layout once; then required cloud compact CI gates. No local heavy build/test, dependency changes, live accounts, broad parity audit or implementation was performed for this contract.

## Paired exactness amendment

Excluded-only refs are displayed read-only (excluded=true), with no remove authority;
removeMemberIds must map to originally included/pinned refs and cannot remove an
exclusion. Reject contradictory/duplicate native membership rather than guessing.
Do not drop an unavailable cached member: retain its full issued identity/title=null;
UI uses a neutral unavailable-chat label, never a raw transport ID as display.
Folder.rules already carries pinned/excluded IDs; readFolderManagement uses that
fresh DTO plus native-held full raw snapshot, never cached summary authorization.
The caller's title edit is explicitly plain text and intentionally clears only its
title formatting; native copies all unrelated fields. Adding chats uses original
cached rows from that account only, never cross-platform identity resolution.
canCreate/canRename/canDelete/canSetChats are App support/proof eligibility, subject
to native current view/config/server validation; they are not guaranteed server
success or limit reservation. Unknown never permits automatic retry of a priorattempt.
Any newmanagement read/search changes originalview and invalidates account siblings;
UI may retain selected IDs only as drafts, must require fresh explicit selection
before write against reissued identities. Actual busy job survives remount/A-B-A.

Inventory PluginSummary gains optional negotiatedApi:{major:number,minor:number}|null,
populated only from actual Host negotiated API. Missing/null blocks new manual
management controls, never infers negotiation from manifest/capabilities. Existing
read-only folder UI remains usable. App independently checks actual negotiation.
