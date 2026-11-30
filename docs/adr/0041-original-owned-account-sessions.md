# ADR 0041: original-owned account sessions

Accepted by primary source/contract review, 2026-11-30. Implementation, independent review and full exact-source cloud verification are still required. Read frozen `schemas/dto/session.json`, sessions params/registry, Rust DTOs and native candidate `fd6087c` (`CH-wt/telegram-sessions`). Native60 and App59 are candidates, not whole-application readiness; App57→59 only after prior dependent batches pass their exact-source gates.

## Exact minimal App surface

1. `listAccountSessions({accountId}) -> AccountSessionsView`
2. `terminateAccountSessions({accountId,sessionContext,sessionId:string|null}) -> null`

```ts
type AccountSessionsView = {
  accountId:string;
  items:SessionSummary[];
  sessionContext:string|null;
};
type SessionSummary = {
  sessionId:string;
  device:string;
  platform:string;
  app:string;
  ip:string|null;
  country:string|null;
  location:string|null;
  createdAt:string|null;
  activeAt:string|null;
  current:boolean;
  official:boolean|null;
};
```

Required native `device/platform/app/current` stay required observations, not nullable/defaulted; optional native fields become REQUIRED nullable App fields. Preserve observed empty strings and false. Times are canonical signed-i64 UTC milliseconds as strings/null; no JS Number truncation or guessed “now”. The pinned Telegram reader decodes native date zero as the actual1970 epoch; preserve it. Only genuinely unavailable optional dates become null. Renderer formats supported dates locally, otherwise reports unavailable time without changing the DTO. `sessionId` remains opaque bounded256-byte nonempty protocol ID; Telegram signed64-bit decimal IDs are validated by its adapter, never numeric JS conversion. IDs are transport identity, not visible debug labels, keys or termination authority.

Only those eleven fields: no native authorization hash separate from ID, API ID, raw TL object/ext, TTL, request-disable flags, tokens, auth keys, paths or login/session files. Device/app/platform/IP/location are literal text, not guessed icons, a location lookup, executable content or links. No IP geolocation/network probing or persistence. Entire App projection <=128KiB (narrower than native1MiB, fitting the existing bounded App transport), max256 rows, each literal string <=4096 UTF-8 bytes. Refuse excess/duplicate IDs/malformed required observations as a whole; never truncate into a different apparent complete list. No cursor, pagination or fabricated total/completeness field.

Native Telegram attests one current authorization. Accepted narrow App invariant: a successful actionable nonempty snapshot has exactly ONE current row; duplicate/missing current is a whole-result error rather than guessing which session is ours. Primary decision: an empty result also refuses as unavailable current-session observation. No read-only empty exception is accepted in this batch; do not claim that there are no other sessions from a missing current authorization. Unknown current state is malformed because frozen `current` is required boolean. A current row never offers Terminate.

Strict params: `sessionContext` required bounded opaque token; `sessionId` MUST be PRESENT, explicit null means all OTHER sessions, non-null means one exact ID issued in the context and observed current=false. Missing is invalid, never silently all others. Use the existing required-nullable field deserializer pattern; ordinary `Option` default missing→None would be unsafe here. No arbitrary session ID or native cursor/raw method fallback. No new plugin/schema/SDK operation required.

## Actual original owner and finite authority

Reuse `pinned::Service` FOUR actual owned jobs, shared state/close admission and real metadata callbacks. Initial list captures genuine Accounts observation BEFORE metadata, then original running token, immutable capability Arc and current-run Host.me identity. Check enabled/Running/Connected/not-reconnecting, sessions capability, original owner/run/caps/storage/stop before/after await and inside final original-bound snapshot. AccountId labels select only the initial read; equal string IDs/births do not authorize replacement owners. Binding is reacquired ONLY from the original observation, held through actual metadata callback, never network-held. No Host identity fanout beyond existing native list behavior.

Read can stay useful when Host.me is unknown, but issues null action context. Known original self ID must remain equal for any proof/redeem/final completion; self changed/missing invalidates, never fallback to persisted AccountRow.me or fresh owner. Native independently captures authenticated self and validates actual current authorization before/after its write. App does not infer self/current from device/IP/app labels.

`sessionContext` is fresh random128-bit opaque metadata, fixed5min/no sliding expiry, max128 live entries without eviction. Store only original owner/run/caps/self/scope epoch, bounded issued ID→current flags, expiry/consumption; no full row, IP/device/name/date payload, query, binding/Life/directory or native client. A list lacking proof capacity may succeed read-only with null context. No persisted registry. Every original list job captures the account's session-proof epoch before native read and checks it in final projection; write invalidation prevents an older held list from minting fresh authority.

Termination requires nonwaiting GLOBAL admission then one account-scoped write guard `(plugin,accountId)` under the same actual gate. Busy/fifth job consumes nothing and queues nothing. After both admissions, consume context and revoke other old session contexts/held read-adoption epochs for that account. Keep the immutable admitted original separate from its revoked issued epoch so its own final receipt can settle. Do not turn another settings/contacts operation into this sessions write lock without a concrete conflict. New list proof issuance while a sessions write is active should be null/read-only (or the explicit read refused busy), avoiding fresh authority over an unsettled session snapshot.

Hold actual guard and owned Life/directory through same Host call, metadata callback and final control even after caller loss. Cancellation signals the native call, then awaits its actual settlement; timeout/Close/disposal never invent permit release. Shutdown drains the same jobs before Core teardown. No extra task pool, lease-bearing context or indefinite job queue.

## Native attestation and truthful completion

Map one App termination to ONE frozen `sessions.terminate`: native ID omitted ONLY for explicit App null. Its candidate performs fresh GetAuthorizations + authenticated identity, rejects missing/current/zero target, issues real ResetAuthorization or ResetAuthorizations, requires actual BoolTrue and fresh full post-read confirming target absent/all others absent and unchanged current authorization. An all-others no-op is supported only by an actual fresh list containing current alone. Object-shaped Empty plus final original bound control is the attestation, not a synthetic cache/event change.

“All other sessions” means ALL ACTUAL other sessions at the confirmed native write, including sessions created since the displayed list. Never promise “only these N listed devices”, exact old count, a transaction frozen at list time, or that metadata labels prove device ownership. UI confirmation explicitly says the displayed list may have changed and the current session is kept. A single target is the exact issued noncurrent ID; native fresh preflight remains final authority. No terminate-current, sign-out, stop/restart or auth/settings changes in this batch.

Preserve marker-first definite refusal versus outcomeUnknown. Fresh-session restriction (native FreshResetAuthorisationForbidden), forbidden/invalid/missing/flood before a possible successful write remain trusted refusal; timeout/decode/lost reply/original control/storage failure after possible dispatch is unknown. Success/refusal/unknown consumes admitted proof; no retry/replay or automatic list refresh/reissue. Null confirms the method, not an optimistically edited list. Retain old rows labelled previous until explicit fresh list. No DB/cache/upsert/receipt/session-file change by App.

## Small paired UI

Account tools expose “Sessions” only for advertised sessions capability. One bounded panel with account/platform context, explicit Refresh/Close; initial list may occur only after active successful watch and a deliberate panel open. Watch failure is read-only; no automatic list on unrelated changes, preferences or mutation completion. Hard owner/run/reset/inventory/storage changes invalidate snapshots/confirmation and adoption immediately. Preferences relabel existing trusted notices without reissue.

Use persistent client/account actual read AND write lanes across Close/reopen and A→B→A; no sensitive row cache in the lane. A new panel cannot overlap an old actual same-account list/write and old completion cannot populate it. Settlement notifies a new watcher to re-enable manual Refresh; it never auto-retries. Separate snapshot/proof freshness from immutable admitted receipt origin so own negative proof invalidation does not suppress valid success, while hard lifecycle/disposal does suppress stale callbacks.

Rows show literal device/app/platform, observed current/official and nullable IP/country/location/time only. Hide unknown optional fields or identify them as unknown, never substitute labels. Current badge is based solely on observed current=true. Proof-bearing noncurrent rows have “Terminate session”; optional “Terminate all other sessions” requires a current-bearing proof and explicit confirmation. Capture immutable account/context/ID or explicit null and literal device label; never put IP/token/session ID in confirmation heading, notices or logs. Cancel dispatches nothing.

Confirmed: “Termination confirmed. Refresh for the current session list.” Unknown: “Sessions may have changed. Refresh before another action.” No Retry/autorefresh/optimistic removal/count/current-state patch. Controls stay unavailable until actual write settles and explicit fresh observation supplies new authority. Full EN/RU, Escape/Close/focus, native form controls and real pointer/keyboard reachability at375×667; bounded scroll body and fixed reachable footer. Preserve current topic and text/reply/caption/Ready/unknown/outbox work; no composer/account keys changed.

## Meaningful gate and excluded work

App/native: required nullable/exact text/time/ID projection; duplicate/excess/current malformed list; hidden fields remain null; empty whole-result refusal; own/self/run/caps/same-ID/equal-birth replacement; foreign/expired/consumed context and unissued/current ID; missing versus explicit-null target; all-other genuine no-op and newly added native sessions; original final check/Empty/marker-first unknown; fifth/global/account busy nonconsumption; real held Host and final metadata callback after caller loss, canceled shutdown waiter and actual guard/dir drain. No writes/receipts/import on listing and no raw auth material in responses/diagnostics.

UI/browser: actual issued proof, current has no action, literal HTML-like metadata/nullable dates, immutable explicit single/all confirms and cancel; held A→B→A read/write + watch delay/failure; no auto refresh/retry/optimistic deletion; fresh manual read, stale/unknown notices; RU/EN375 focus/pointer/keyboard and exact existing draft/job retention. Synthetic browser fixtures do not prove real Telegram or native credentials. No runtime/tests/build/deps executed for this proposal.

Excluded: web authorizations, account.sign_out/current-session removal, login/QR/session import/export, passwords/2FA/privacy/security settings, auth TTL edits, session-file cleanup, push/login notifications, geolocation and device trust claims. No frozen API amendment is required for the bounded two-method workflow; broader controls need separate primary review.

## Primary clarifications

The two App operations and exact eleven-field projection are accepted. Use a REQUIRED nullable target deserializer: omission must never terminate all others. Reject new same-account list work while actual termination is admitted; previously admitted list work must fail old scope adoption after invalidation. Keep session write admission separate from contact/block guards because no concrete shared mutation conflict is established. All-other means actual other native sessions, preserving actual current; no current-session sign-out, credentials or file changes. Native60/App59 remain dependent candidates until exact full gates pass; none of the source approvals is release acceptance.
