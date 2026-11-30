# ADR 0040: original-owned contact lookup and bounded editing

Accepted by primary source/contract review, 2026-11-30. Implementation and full exact-source cloud verification remain required; acceptance is not runtime evidence. Sources inspected: `CH-wt/contacts-blocking` frozen `schemas/methods/contacts.json`, Contact/Profile DTOs, `plugins/telegram/README.md` (candidate58/120), `telegram_plugin/contact_edit.py`, App `profile_cards.rs` / `contacts_controls.rs` and ADR0038; current main `docs/READINESS.md`. Main49 and following App52/54 candidates are separate checkpoints, not readiness percentages.

## Accepted scope

THREE accepted App operations, one per existing native method. If viewer54 is promoted first, App54→57; otherwise count against the actually accepted parent. No new plugin method or generic arbitrary-ID RPC.

1. `lookupUsername({accountId,username}) -> LookupView`
2. `lookupPhone({accountId,phone}) -> LookupView`
3. `setContact({accountId,userId,contactContext,change}) -> null`

Exact accepted `LookupView`:

```ts
type LookupView = {
  accountId: string;
  contact: LookupContact | null;
  conversation: LookupConversation | null;
  contactContext: string | null;
};
type LookupContact = {
  userId: string;
  displayName: string | null;
  firstName: string | null;
  lastName: string | null;
  username: string | null;
  phone: string | null;
  isContact: boolean | null;
  isBot: boolean | null;
  isDeleted: boolean | null;
  isVerified: boolean | null;
  isPremium: boolean | null;
};
type LookupConversation = {
  chatId: string;
  kind: 'group' | 'channel';
  title: string | null;
  username: string | null;
  isForum: boolean | null;
};
```

All listed nullable observations are REQUIRED fields in App output. Native absent/null maps to unknown `null`, never false/empty/default. Actual observed empty strings stay empty strings. Do not reuse the cache-oriented ChatSummary with fabricated unread/posting/pin/draft fields, or ProfileSummary with invented required displayName. No avatar path, raw extension, access hash, queried value or credential. Both result branches null means “Not found or unavailable”; phone privacy must not imply “not registered”. Both non-null is an unsupported ambiguous whole result in this narrow App projection; phone must never return conversation. Native Telegram currently returns exactly one branch. Unknown conversation kind refuses honestly rather than guessing.

Add OPTIONAL nullable `ProfileView.contactContext?: string|null` to the existing successful **sender** profile response, independent of ADR0038 `userContext`. Old/absent stays read-only; own profile issues no contact authority. This is an App-only amendment to the original read-only profile contract, approved here by primary review. Existing profile Refresh supplies a new observation; lookup cards require an explicit new lookup, using the still-open private form or re-entered query after close. No extra addressed-profile operation is necessary for this batch. Group/channel lookup is a useful literal identification card, with no Open/Join/Send claim.

## Explicit field intent, not null-as-clear

```ts
type FieldIntent = {kind:'preserve'} | {kind:'set';value:string};
type ContactChange =
  | {kind:'add';fields:{firstName:FieldIntent;lastName:FieldIntent;phone:FieldIntent}}
  | {kind:'edit';fields:{firstName:FieldIntent;lastName:FieldIntent;phone:FieldIntent}}
  | {kind:'remove'};
```

`change` and each field intent are strict required discriminants; reject unknown fields, null intents, extra remove fields and clear intents. Renderer ID must exactly equal the proof's issued user. `add` requires observed isContact=false, `edit/remove` require true; unknown does not authorize membership writes. Reject a no-change edit before native dispatch. `add/edit` maps to native `add:true`; remove maps to `add:false` with NO first_name/last_name/phone parameters. Native no-op attestation remains allowed if live membership has changed since observation; null success confirms the method, not a freshly refreshed card.

`preserve` maps to OMITTED native field, never forwards an old renderer value. `set` maps only its literal explicit value. Names bounded256 UTF-8 bytes, well-formed Unicode and nonblank; phone optional leading `+` and1..15 ASCII international digits, bounded32bytes. Do not silently trim/normalize names, fill phone from lookup input, or overwrite fields just because an input was prefilled. Native confirmed phone comparison can ignore the optional `+`; App must not promise exact presentation rewriting.

- Existing unknown/hidden field: `null` is unknown, not empty. Preserve may require a native field unavailable to AddContact; current native correctly refuses Unsupported BEFORE a write. In particular editing an existing name while phone is hidden cannot preserve that phone. UI explains this limit; an explicitly supplied replacement phone can permit the change, but the query number is never implicitly that replacement.
- New contact: omitted first name uses only an actual native nonblank observation; otherwise user must explicitly set it. Omitted last name/phone may initialize an empty NEW entry under existing native semantics. This is not clearing an existing field. Label optional new fields accordingly.
- Clearing existing first/last name/phone is intentionally unavailable. Empty input is a validation issue, not deletion. No toggle named “clear” may secretly forward empty/null/omitted values. Removing the contact is separate and affects only address-book membership, not chats/history.

The existing frozen Option<string> native signature collapses absent and null to preserve; this batch does not change it. The App tagged intent preserves user meaning before mapping. A real explicit clear workflow needs a separately reviewed native/schema/SDK amendment and known-clear postcondition, not a UI workaround.

## Original ownership, proof and actual completion

Reuse `pinned::Service` shared FOUR actual jobs and metadata `read` callbacks, original-owned `AccountStorageObservation`/run/capability Arc controls and shutdown drain. Initial lookup captures genuine Accounts owner BEFORE metadata; accountId is only a selector for that initial capture, never the owner proof. Check enabled/Running/Connected/not-reconnecting, original run/caps/storage/stop and exact capability before/after actual Host await and within final bound snapshot. No lease across network await; capture/reacquire ONLY the same genuine original binding for metadata. No contact/conversation ingest, implicit write, receipts, history hydration or contact import.

`contactContext` is a separate random opaque128-bit token, fixed5min, at most128 lease-free entries, no live eviction. Store only original owner/run/capability/self identity, exact issued user ID, observed isContact, source identity and consumption/expiry. Do not retain query, names, phone, Contact/Profile payload, Life, binding or directory lease in this registry. Lookup source binds exactly the native-resolved user; sender source binds actual original parent/topic/message birth, rowKey/sent/direction/sender, including the actual target topic when Whole chat is selected. No token borrowing from History/userContext/search.

Issue write authority only for a known nonself user under SAME original-run Host.me identity, contacts.edit capability and known membership. Self/unknown Host.me/unknown membership/capacity returns null proof while lookup/card stays read-only; never infer self from labels, direction, account ID or persisted me ID. Recheck that exact self identity, run and capability Arc at redemption and final completion. Native fresh exact-user preflight remains final authority for live membership, hidden fields, self/deleted/unavailable targets. Lookup alone is not a full-profile or cache observation.

Consume only AFTER shared global and nonwaiting same-user admission; busy refusal consumes nothing. Reuse/extend the existing user guard rather than introducing overlapping profile/list/lookup write lanes. Retain real pending guard and Life through actual owned job, Host settlement and final callback after caller loss; request cancellation signals native cancellation then awaits that same call. Close/reopen or account switch does not invent settlement. Drain before Core teardown.

On admitted contact mutation conservatively invalidate that account's earlier contact lookup/sender action contexts. Cross-invalidate relevant existing ADR0038 user action/read authority too, or share its scope epoch: contact metadata is now stale and must not leave another old card writable. The admitted immutable mutation uses its original owner/run/source guard independently of its own revoked issued epoch, just as existing blocked writes do. No post-write automatic capture/reissue. Other in-flight original reads may finish physically but cannot issue/adopt replacement authority after the local write epoch changed.

Call exactly frozen `contacts.set`; trust only genuine object-shaped Empty native attestation plus final original-bound source check. No fake ContactUpsert/profile patch/change event, no optimistic requested field copy. Preserve marker-first definite-refusal versus outcomeUnknown mapping. After possible dispatch, timeout/decode/lost reply/storage/run/capability/source loss is unknown unless native definitely proves refusal. Native already requires actual AddContact/DeleteContacts ACK plus exact-user post-read; no second App “confirmation” write/read fanout. Success/unknown/refusal consumes action authority and requires explicit fresh observation before another mutation; no automatic retry/replay or lookup-on-completion. Read timeout is a read failure, not mutation unknown.

Phone lookup remains one actual native attempt per3seconds/account without queue or auto retry. Reuse native persistent monotonic cooldown, not an App timer claiming a send occurred. UI may show trusted FloodWait seconds, but enables another attempt only on deliberate submission after its actual pending read settles. No debounce/live lookup/autocomplete/enumeration. Do not persist query/form to localStorage, URL/history, cache/log/error text, contexts or telemetry; no method parameter dumps. Keep bounded query only in the active private form/immutable in-flight request until completion/close, then clear. Returned phone is ONLY the actual nullable native Contact.phone; never echo lookup input as a discovered or editable phone. Existing Profile phone follows the same rule.

## Paired UI

- Selected account tools: capability-gated “Find a user or chat” panel; explicit Username/Phone mode, submit and Close. Changing mode/input/account or closing invalidates results; no automatic reads. Readiness is successful watch registration plus current original scope. Separate client/account actual pending read lane survives A→B→A and close/reopen; old response never adopts into a new panel. Phone mode explains privacy and3second attempt limit without revealing submitted phone in notices.
- A literal result card shows account/platform and only observed fields. Unknown versus observed false/empty stay distinct. User proof permits Add, Edit or Remove as above; group/channel is read-only with no manufactured cached chat/navigation/sending. Existing sender ProfileCard gains the same contact form; own/old/no-proof profiles remain read-only.
- Explicit field intent controls default Preserve; entering text alone does not silently change intent. Confirmation captures immutable account/user/proof/change and literal observed name. Remove explicitly states that messages/chats remain. Cancel dispatches nothing. A separate private phone edit field does not inherit the search input. Do not put phone in confirmation heading/toasts.
- One persistent client-keyed pending-write ledger shared with existing user actions, bounded actual jobs only. Hard owner/run/reset/storage/source/disposal changes revoke adoption, not physical admission. Keep unknown origin intent honestly retained until user dismisses; no Retry and no optimistic state flip. After success show “Contact change confirmed. Read again for current details.” Keep previous observations visibly old.
- Full EN/RU, keyboard/focus/Close and actual375x667 pointer reachability. Theme/locale relabel notices without reissuing queries or clearing pending work. Preserve selected topic/full-thread text/reply/caption/Ready/unknown/outbox state; no composer keys or cross-platform merge.

## Required amendments versus excluded gaps

Primary review accepts the three App methods/count, exact safe Lookup DTO, tagged field-intent mapping, optional sender contactContext and independent proof/shared invalidation policy. No arbitrary-ID write authority or new plugin method is accepted. No frozen plugin/schema change is needed for this narrow scope. Capability absence stays unavailable; do not expose Telegram-only success claims for MAX.

Separate future work: explicit clears/hidden-field preservation that the native API cannot currently prove; cached address-book browse/contact list freshness; lookup→actual cached conversation materialization/navigation/starting a DM; contact import/sync/address-book discovery; avatars/profile edits/privacy exceptions/private notes; cross-platform identity merge. Current native lookup cannot authorize any of these by itself. Do not amend generic frozen Contact or Conversation with guessed fields to claim them.

Meaningful gate: real Host/native exact lookup branch/alias/hidden phone/no imports; malformed/dual/foreign results; unknown versus false membership; self/unknown self proof; same-ID/equal-birth replacement, run/caps/source changes; Preserve of unknown fields and Unsupported before write, strict no-clear mapping; positive original-bound null success/definite refusal/unknown; fifth busy nonconsumption and same-user contention, held actual call/caller loss/shutdown drain; cooldown survives restart with no phone retention. Browser actual proof issuance, explicit confirmations and no auto lookup/retry, A→B→A held read/write, literal HTML-like labels, no query logging/persistence, EN/RU375 and existing draft/job state. Source proposal alone proves none of these runtime checks.

## Review clarifications

Username is bounded to256 UTF-8 bytes and validated against the existing native grammar; phone follows the existing strict ASCII bound before Host dispatch. Do not add URL parsing or guessed user/chat IDs. A reported deleted user receives no contact write proof. Fixed five-minute context expiry is not extended by read/use. All shared user mutations hold the same genuine nonwaiting per-user guard across block/contact controls; stale context invalidation remains negative metadata, never physical completion. The source parent includes unpromoted ADR0036–0039: do not promote this dependent batch without their full exact-source gates. The public App API becomes57 operations only after all prior accepted operations are integrated and verified.
