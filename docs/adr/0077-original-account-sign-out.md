# ADR0077: explicit original Telegram current-account sign-out

Proposal 2026-12-06. Exact base `f9951ca7c6990446bb2130f78710d88e85b50d50`
contains verified ADR0076 source `efbae8e98c7ad93c84a78b5d5ad209abd41cc3a5`,
merge `c6e13bd3b0959d0e4684a8198c8ae20ff25a8db0`, public
`87a2b606562acc617c6d5d455a4a312cad699e20`, Verify47678487346:
App144/nativeTelegram108 of129, API1.15/database-schema16. This ADR changes no
implementation, readiness, inventory or version. Root focused contract review is
required before any builders. Continuous rebuild permission authorizes no live
sign-out, session-file deletion, secret access or local application execution.

## Bounded result and primary evidence

In one connected human Telegram account's controls, explicitly read which account
is being addressed, review **Sign out this Telegram session**, then Apply once.
The action targets the authorization of this app's captured original client/sender,
not another listed device. It also disables this local account before sending the
remote request. Successful completion then closes and removes only the original
plugin-owned session and its exact original runtime credentials, reports
`auth_required`, and preserves the local account/settings, Core settings credentials,
cached chats/history/outbox and unrelated files. Local disabling is part of the
human-reviewed effect, not an inferred server result. It remains false after the
action; `auth_required` is a separate authentication-state fact. Other accounts
and platform-separated chats remain separate.

Telegram's [auth.logOut](https://core.telegram.org/method/auth.logOut) takes no
parameters and returns auth.LoggedOut, not Bool. [User authorization](https://core.telegram.org/api/auth)
is associated with the client's encryption key. The server may include a credential
for subsequent login in [auth.loggedOut](https://core.telegram.org/constructor/auth.loggedOut).
The official pages currently describe layer225; the locked Telethon1.46.0/layer233
source has the same relevant constructors:

```text
auth.logOut#3e72ba19 = auth.LoggedOut;
auth.loggedOut#c3a2835f flags:# future_auth_token:flags.0?bytes = auth.LoggedOut;
```

This action never calls auth.resetAuthorizations, account.resetAuthorization,
account.deleteAccount or a web-authorization termination method. In particular,
[auth.resetAuthorizations](https://core.telegram.org/method/auth.resetAuthorizations)
addresses other authorized sessions and is a different operation. No session-list
request, authorization hash chooser, other-device revocation, account deletion,
remote data removal or automatic new login belongs to this slice. We do not infer
any additional Telegram-side effect beyond acknowledgement of the one request.
MAX and bot accounts remain unsupported here, although Telegram itself permits
bots to invoke the raw method.

The pinned Telethon AuthMethods.log_out convenience method invokes the request,
turns an RPC error into False, changes internal authorization state, disconnects,
deletes the session and sets it to None. It is not the primitive for this feature.
Use one purpose-owned raw LogOutRequest and a separate original-owned suspension/
teardown path. No truthy helper result or local state change is acknowledgement.
Private source-provenance.json retains primary page copies/URLs/hashes, wheel SHA,
15 extracted-file equality checks and relevant exact source-segment hashes.

The official future-token login optimization is deliberately not implemented.
Validate the entire bounded received optional token, then discard it. Never store
it in secrets, SQLite, account settings, cache, renderer state, receipts or logs,
never include it in a subsequent auth.sendCode and never use it to bypass a new
interactive sign-in. Bounded temporary decoder bytes may exist until owned
settlement; Python immutable-byte memory zeroisation is not claimed.

## Existing boundaries that must remain distinct

Frozen `account.sign_out({account_id})->Empty` is a normal capability-gated method;
it is not an SDK lifecycle builtin. Its registry timeout is60s, progress=false,
capability sign_out. Neither Telegram's current manifest nor decorated handlers
implement it. Preserve old AccountParams and Empty/open-result behavior on old
peers, including typed default Empty and absent/optional-null additive ACK.

Root AS-C1 decision preserves plugin-api.md section11.23: successful
`account.sign_out` ends the platform session, removes the plugin's original local
session and exact runtime credentials, then reports `auth_required`. The rejected
`disable_preserve` alternative is not an opt-in amendment or a separate method.
API1.16 adds original reviewed authority and completion evidence to the same
successful effect. Legacy unreviewed AccountParams/Empty and cleanup/status
semantics remain unchanged outside the profile. The exact cleanup capability and
failure ordering below are part of the contract; no builder may replace them
with broad account removal or unchecked Telethon `session.delete()`.

Existing account.stop cancels account tasks, calls on_account_stop and drops the
SDK Account. It does not send auth.logOut. Accounts.set_enabled(false) persists
enabled=false, revokes the run and immediately stops it. Accounts.remove invokes
controlled owner/root closure, deletes the row and secrets, and may remove the
account directory. Neither operation may be substituted for remote sign-out.
Calling ordinary set_enabled(false) before the final would revoke the very run
needed to send and correlate it; calling it only afterwards leaves a crash window
where an uncertain old session is automatically started. A dedicated, narrow
lifecycle handoff below is therefore required; a generic boolean bypass is not.

Current Native _supervise reconnects after network loss and uses cached get_me
for ordinary startup. Its background reconnect/auth recovery must not restart a
retiring sign-out client. Existing session.disconnect closes the SQLite session
without deleting it; preserve that distinction. Existing sessions.terminate
explicitly refuses the current authorization and remains unchanged.

## Minimal typed seam

Propose API1.16.0 and one new read-only method:

```text
account.preview_sign_out({account_id})
  -> {version:1,can_sign_out:boolean,self:SignOutSelf|null,
      proof_id:string|null,read_id:int64|null}
SignOutSelf={user_id:string,display_name:string}

sign_out.preview:true
sign_out:{review_profile:1,scope:"current_authorization",
          local_suspend:"disable_cleanup_on_ack",future_auth_token:"discard"}
```

Every shown field is required and closed. Literal booleans, exact integer1 and
exact profile literals/keys are required; old literal true is not this profile.
Require original initialize/API major1 minor>=16, active original preview/final
handlers and original raw receive/publication/lifecycle implementations. Actual
Rust and Python SDK request/result paths enforce the exact profile before lossy
projection. No permissive generic fallback on a partially advertising peer.

Preview params are exactly account_id. Account IDs retain their existing bounded
syntax and must select the actual running original SDK Account. SignOutSelf has
a positive canonical signed64 decimal user_id and nonblank safe literal display
name, each bounded by the existing account-label/self validation limits (display
name at most4096 UTF-8 bytes). Never expose phone, access hash, IP, DC address,
auth-key ID/material, session file path, authorization hash or login token.

Supported preview requires self plus non-null native proof/read tuple. A fully
validated but unsupported human/self state yields can_sign_out=false and all
three nullable fields null; missing/null/false-as-absent distinctions must survive
both SDKs and all App transports. Malformed/foreign/incomplete/overbound data
fails and cannot fabricate a safe empty observation. Native proof_id is a per-run
nonreused opaque64-lowercase-hex token, read_id the exact original published
positive signed64 JSON-RPC integer ID. No cached Profile/session row issues it.

Reviewed final and ACK are exactly:

```text
account.sign_out({account_id,review:{proof_id,read_id}})
  -> {sign_out:{version:1,proof_id,read_id}}
```

No caller-supplied user/session/key, local deletion flag, enabled value or mutable
cleanup policy is accepted. Consume the original tuple synchronously before any
sibling invalidation/await. Bind the fixed disable/cleanup-on-ACK/discard policy to that
original capability/read lineage, never a renderer choice. No nonce/read-ID reuse,
latest-by-account lookup, equal DTO or restored account/run can recreate authority.
The advertising Native peer serves only this reviewed final; its unreviewed setter
and generic preview/final bypass refuse. Legacy third-party SDK handlers outside
the new profile retain the frozen broad behavior below.

Raw duplicate members, escaped aliases, method/params ancestors, selector/ID and
ACK correlation are checked on original spans before map/default/Empty collapse.
Unreviewed legacy AccountParams->Empty remains unchanged outside the new profile:
absent/default/null optional ACK stays compatible, non-null optional ACK validates
losslessly including duplicates. A reviewed missing/null/bare Empty ACK refuses.
No new error/refusal status, error allowlist, remote no-effect inference or generic
error-taxonomy change is introduced.

## Original observation and one remote mutation

Capture the actual original enabled AccountRow/birth/plugin, storage issuer/root/
generation, host run/connection/initialize/negotiation/manifest/caps, Native SDK
Account/params/data, client, sender, transport/receive loop and actual sync_lock.
Require connected, accepted, nonreconnecting account and full original human self;
reject bots, deleted/min/support users, unavailable access hash or changed session
identity. Reuse the accepted bounded original fresh-self validator and raw
users.GetUsersRequest([InputUserSelf()]); do not use cached get_me, resolver,
username discovery, session listing or account.GetAuthorizations as authority.

Under the existing actual account/settings lane and same actual sync_lock, one
purpose-owned fresh self read supplies preview. Native retains detached original
self ID/classification/input hash and safe label plus actual issuer lineage.
Host seals original published read correlation in a noncloneable purpose-specific
read/review/update authority. Human waiting keeps detached metadata only: no
worker permit, storage/DB/network lock, directory FD or lifecycle mutex.

At final, recheck original owner/support/deadline and repeat the same fresh raw
self read before logout. Exact original self identity/classification/input hash
must match. Any external run/account/support/session/owner change refuses before
logout; equal-restored state never repairs a revoked generation. No second
preview, new proof, expiry extension or adoption of a newer self. The planned
local suspension's exact original continuation is the sole controlled exception
to the operation's own enabled/run changes; it authorizes neither a new read
proof nor any unrelated remote work.

After successful preflight, check cancellation/current original continuation and
deadline immediately before native mutation publication, with no intervening
await. Send exactly one raw LogOutRequest on the captured original sender. No
retry, reconnect/replay, flood sleep, extra authorization request, hidden postread,
second logOut, rollback, automatic enable or compensating sign-in follows.

The distinct sign-out raw purpose validates the original request/result decoder,
CIDs/registry/aliases/serializers/readers and sender/req_msg_id correlation. Preserve
all existing purposes and exact profile-photo.write_dispatch -> clear.writer
bridge. The result is not a Bool singleton: validate original auth.LoggedOut
body before generated reader projection/allocation, with exactly known flag0,
correct TL bytes length encoding/padding and complete suffix consumption. Local
support bound: optional token0..4096 bytes, complete native result at most8192
bytes; overbound/unknown flags/constructor/trailing data cannot acknowledge.
Both absent and present-empty token encodings are valid when genuinely received.

Only that original request's received complete LoggedOut can mint its private
remote-receive fact. It is necessary but insufficient for the final native ACK:
that ACK also requires the original cleanup and `auth_required` completion below. A locally constructed LoggedOut, locally resolved
Future, copied marker, foreign/later response, generic Empty, BoolTrue, Unauthorized,
disconnected event, missing session or a later failed self getter cannot do so.
ACK carries no token/body/key data. Original remote-receive provenance remains
bound through owned teardown, exact cleanup and authentication-state publication;
it is not transferred as a successful final before those facts complete. Temporary
opaque result bytes are released through actual owned settlement.

Once logout may have been published, every exception/error/loss/malformed result,
including a genuine correlated RPC error, remains unknown/retry_safe:false.
A genuine received error may drain actual work, but supplies no ACK, healing or
certificate that the server changed nothing. EOF is not success even if Telegram
normally closes a logged-out connection. Successful later sign-in/self state
never settles, retries or adopts an older unknown attempt.

## Durable local suspension and actual lifecycle handoff

The human-reviewed action always leaves the local account disabled once its
suspension commits, whether remote logout acknowledges, is unknown or fails later.
Before suspension commit, validation/busy/cancellation failures change no enabled
value and send no logout. Never restore enabled=true automatically. This uses the
existing AccountRow.enabled bit; no session/secret/cache migration is proposed.

Introduce a purpose-specific Accounts-owned noncloneable continuation, not a
public constructor, wire flag or generic ignore-enabled parameter. Its issuer is
the actual Accounts service and original final allocation. It binds original
row/birth/root/storage generation, original host/client run, consumed native tuple,
fixed deadline, pending attempt and the exact one-shot local suspension transition.
It is never serialized or accepted from a renderer. Host typed final requires this
continuation; generic call/raw reviewed sign_out on an advertising peer refuses.

Final admission reserves the receipt and consumes review synchronously, acquires
existing actual same-account lifecycle serialization nonwaiting, then establishes
an account-wide retiring admission fence. Reuse/extend the existing account/run
lifecycle admission, not a new job pool or per-thread SendFence domain. Block new
ordinary RPC, sends, sync/ingest publication, auth/reconnect, settings/re-enable/
restart/removal and other account jobs for this original account while retiring.
Metadata-only status/exact unused-token cleanup remain pure. Other accounts keep
working. Existing durable cached files are not treated as active native jobs.

The fence must cover already-admitted work as well as future calls: before logout
publication, require original actual same-account application/native send/receive/
writer jobs other than this final and its lifecycle owner to have settled, or
refuse busy without sending logout. Do not equate empty maps, cancelled tokens,
a closed view or a cached status with actual closure; inspect original owners.
Do not forcibly discard pending/unknown work, delete its retained sources or queue
logout behind an unbounded drain. Existing known unsettled work can make this
bounded slice unavailable. Native mirrors the retiring fence at original sender
admission and direct handler paths; essential MTProto service transport behavior
must not be mistaken for an application mutation or used to forge a self proof.

Inside the original counted account metadata worker, compare the exact original
row/birth/settings/run and persist enabled=false transactionally, retaining all
other columns and bytes. Publish the appropriate existing account-enabled notice.
Crucially, do not call ordinary set_enabled(false), revoke/stop the original final
or restart the account here. The exact continuation alone keeps that one original
client/read-preflight/logout/response/drain alive; all ordinary origins are revoked.
A separately initiated disable/enable/remove/save-settings/start/stop still vetoes
the final before publication. Restoring equal row values or changing the label
cannot grant the continuation or revive the review.

If suspension commit fails, no native logout is sent. Once it committed, any
later local/preflight/transport failure preserves local suspension:
**enabled remains false**. Return/retain a safe unknown receipt if a final attempt
was already reserved; never claim remote acknowledgement from local suspension.
This deliberately conservative receipt does not assert that a preflight failure
sent logout. A visible local-disabled label must remain separate from server
outcome. No local rollback or hidden second attempt is allowed.

Suppress _supervise reconnect and auth recovery for the retiring original client
at actual Native final admission, before its first await or logout publication.
The Core DB commit is not claimed to synchronously mutate another process: any
transport/run change before Native accepts that continuation still refuses the
original final, leaves local suspension in place and requires owned stop/drain.
After genuine received LoggedOut, arrange original-owned disconnect and actual
SQLite close, then the original cleanup/completion below, before publishing the
successful final response. A received error or irrecoverable transport loss still
requires owned disconnect/close/drain but authorizes no credential/session deletion.
Normal close may flush already-owned session states/entities; this is not a
byte-identical-file promise and cannot ingest new results or save future tokens.
Do not call the raw helper `log_out()` or unchecked `session.delete()`: both obscure
required ownership/error facts. SDK account.stop happens only after the original
final response publication or undeliverable-writer settlement; it must not cancel
that reply. Teardown/worker joins retain original work even if caller disappears.
Failure is not permission to delete a foreign replacement, release live work or
retry logout.

### Exact original cleanup and completion

This is Linux original-root cleanup, not account removal. `HostConfig.state_dir`
is the selected account root's fixed `state` child. Current `session.session_path`
opens only `state/telegram.session`, requires a regular no-symlink single-link
file and mode0600, then pinned Telethon `SQLiteSession` opens that same filename.
It neither appends another suffix to this name nor writes the session in cache.
Capture an Accounts-issued cleanup continuation with original account birth/root/
state directory anchors and storage generation, actual Native Account/client/
SQLiteSession identity, and original main-file device/inode/mount/link identity.
The Core continuation is not an OS descriptor transfer to the plugin. Native
independently mints a private file-cleanup capability from its original SDK
AccountStart/client/session lineage, consumed final and anchored state directory;
Core retains the matching original storage/root allocation and trusts only the
pinned purpose implementation's completed final. Neither side reconstructs the
other's authority from a DTO. Only the actual final acquires live descriptors/
namespace mutation protection; human review retains metadata. No renderer path,
resolved string, later same-named
file, parsed manifest or equality of user/account IDs can create an unlink grant.

The supported fixed file inventory is one original `telegram.session`. Known
SQLite sidecar basenames are `telegram.session-journal`, `telegram.session-wal`
and `telegram.session-shm`. They are not wildcard deletion targets. Fresh preview
and final support checks refuse pre-existing WAL/SHM or an ambiguous leftover
journal, unknown session type/path or any duplicate live opener. Ordinary transient
SQLite journal activity by the captured connection must settle through its actual
commit/close. After every original sender/exported sender, update/auth/sync worker
and SQLite handle has closed, all three sidecars must be absent. Any residual or
foreign sidecar refuses cleanup; do not delete it, checkpoint it through a new
connection, reopen the database, or glob/list the directory for more candidates.
This deliberately narrow subset can be unavailable for other journal modes.

The cleanup worker retains the exact original account lifecycle/storage allocation
and anchored private state-directory mutation right, excludes original and new
openers, rechecks original owner/generation/anchors and verifies the main pathname
still denotes the captured regular single-link file. Refuse symlink/hardlink,
root/state replacement, inode/mount replacement, remove/re-add/alias or a new
unrecognized entry. Use descriptor-relative no-follow bounded mutation under the
actual protected namespace; a bare `lstat(path); unlink(path)` or a reconstructed
path is insufficient. POSIX unlink is not atomically conditional on an earlier
inode check: the implementation must demonstrate actual exclusive namespace
ownership against all application writers and replacement checkpoints, or decline
support rather than claim that metadata checks alone close that race. No recursive
removal, `Accounts.remove`, account-directory cleanup, arbitrary-file overwrite,
secure-erase, journal deletion or borrowed managed-media removal permit is allowed.
An absent main file is not independent success unless this same original worker
already positively completed its unlink. Retain the original descriptor through
unlink observation and actual close, sync the containing directory where required
for completion, and verify exact main-file and sidecar absence without reopening
or recreating the session. `unlink` does not prove cryptographic erasure, removal
from backups or erasure of memory/other pre-existing descriptors.

The secret inventory must be explicit, not discovered by reading values or deleting
an entire namespace. Current Telegram production contains no `set_secret`,
`delete_secret`, `secrets.set` or `secrets.delete` producer. It reads only
`api_hash`, `proxy_username`, `proxy_password` from the original runtime bundle.
For this supported original client, the fixed deletable key set is exactly those
three names **when present in the original Host-issued runtime bundle**, bound to
`(plugin_id="telegram", original account birth, original runtime-secret generation)`.
No unknown runtime key is accepted by preview/final: an older/extended bundle needs
its own reviewed inventory, not enumeration or a guessed deletion. No future token
is written, so it never adds a key. The current absence of production write calls
is not proof that an existing runtime bundle is empty or that older keys vanished.

Core settings credentials live in the separate `telegram/settings` namespace:
manifest x-secret `api_hash`, `proxy_username`, `proxy_password` and plaintext
`api_id`/proxy settings are Core-owned configuration, not runtime writes by this
plugin. Preserve them. Do not infer namespace ownership from equal key spelling,
`account.secrets` alone or the merged settings form. Only the original runtime
bundle/purpose-owned Host issuance identifies the deletable subset; no new
`get_all`/keyring scan or secret-value logging/comparison is introduced by this
operation. After file closure/unlink, use account-scoped `secrets.delete` for each
captured present runtime key and await its actual success. This requires a minimal
API1.16 original-purpose extension on that callback, not a new secret method:

```text
secrets.delete({account_id,key,
  sign_out:{proof_id,read_id,final_id}}) -> {}
```

The extension is required/closed only for this reviewed cleanup; fields use the
original consumed tuple and exact published positive signed64 final RPC ID.
Host validates original duplicate-preserving spans before generic projection and
matches the callback to its same pending final/continuation plus captured key set;
consume each key's callback grant once. A missing/null/foreign tuple, another
account, arbitrary key or generic callback during retirement refuses. No caller-
supplied value, namespace/path or broader policy is accepted. Legacy callback
params/results outside this new profile stay unchanged; no extension supplies a
new read/final authority or bypasses actual keyring settlement. Native still sends
an actual account-scoped `secrets.delete`, not a fabricated in-memory removal.
An empty captured set needs zero delete requests, not invented credentials. Never call
`Accounts.delete_account_secrets`, which deletes both namespaces. Secret callbacks
must be tied to the same retiring Account/original continuation and real keyring
operation through settlement; existing generic callbacks or same account ID after
replacement are not cleanup authority. Concurrent secret/settings changes revoke
before deletion; a generation/owner mismatch refuses rather than deleting a newer
value. Preserve the underlying store's namespaces and do not claim atomic
compare-and-delete from a key string alone.

After positive main-file cleanup and all required runtime-key deletions, publish
and commit the original account's `status:auth_required` through the real SDK/Host
observation path before successful final ACK publication. Keep the retiring Account
alive for this exact callback and reply only; it cannot reconnect, emit unrelated
updates, create a new SQLiteSession or resume auth. The dedicated lifecycle
continuation accepts this own completion event without accepting a foreign lifecycle
change. Host retains the genuine source-bound authentication-state observation even
when the original account subsequently becomes stopped; the App separates this
fact from persisted `enabled=false`. A generic disabled/stopped/disconnected row,
unbound status notification or equal later `auth_required` is not completion proof.

Remote LoggedOut, local close/unlink, each runtime deletion and authentication-state
observation are separate original facts. The final typed ACK and acknowledged App
receipt require all of them. A remote ACK followed by cleanup/status failure retains
an internal known-remote-ACK phase but returns/keeps nonretryable unknown for the
combined operation, with safe wording about incomplete sign-out rather than falsely
asserting that the remote outcome is unknown or that local secrets were erased.
Partial local cleanup is not rolled back; never recreate a session/key, retry remote
logout, automatically retry a failed deletion against a later pathname/value, or
reinterpret cleanup failure as remote no-effect. Manual Check remains lookup only.
Current actual cleanup/teardown work stays owned until real settlement; a terminal
error does not retain an already-settled OS operation forever, but it does not grant
new work or release still-live handles. No expiry/caller loss/status lookup destroys
that ownership. Local completion work admitted by the original genuine ACK may
finish after the public deadline; this extends no remote admission or review and
cannot turn an expired/unknown receipt into an invented success.

A crash after suspension/remote ACK but before complete cleanup leaves the account
disabled, not automatically cleaned or acknowledged. This slice restores no cleanup
journal/receipt or by-ID deletion job on restart. Surviving session material after
unknown/partial failure is explicitly possible. Later Enable/Login or existing
account removal requires its own separate action after actual drain; it cannot
heal this attempt or reuse its cleanup capability.

The same actual App account/settings/global4 allocation, lifecycle guard and
storage original-work activity travel unchanged through Host queue/real writer/
reader, Native sender and teardown. Add proofs/provisional reads/receipts/watches
as the17th family in the existing combined64 budget. No new pool, live/pending/
unknown eviction, queued admission or restart reconstruction. Fix original+60s
before validation/await independently at each boundary; Host clamps original App
expiry. Status/final never renew. Autonomous expiry revokes unused authority,
not actual pending sender ownership or retained unknown receipts.

Retain current first-positive-byte publication mutex/reader gate, prewrite/Pending
refusal and same-Work terminal claim. The planned own retirement/disabled notice
must not cancel an already transferred genuine ACK via a stale watchdog. External
owner replacement/revocation remains independent. Actual queue/partial/flush work
keeps root removal veto after result transfer, timeout, logical stop and caller
loss until real owned release; process death requires writer/reader joins.
Removal refusal/rearm must retain the same original outstanding-work count.
Do not reuse destructive removal close/delete authority for suspension.

Crash after durable suspension cannot auto-start that account on the next launch.
No receipt is restored from equal disabled state, filesystem existence or later
server state. Pending/unknown receipts live in the current client session only;
disabled persistence is not evidence that logout reached Telegram. An explicit
later ordinary Enable/Login is a separate user action after owned drain, with
its existing checks; it never replays logout or heals an old unknown. If the old
server authorization survived an unknown logout, enabling may resume it; UI must
say so before that separate recovery action. Do not auto-launch recovery here.

## Admission and four App operations

Every same-account authority-producing read/write, including raw/direct/internal
calls and failed validation/support/readiness, revokes provisional/issued sign-out
reviews before await/map projection. Include all existing family admissions,
legacy native folder/refresh, sessions operations, auth and lifecycle paths.
Sign-out read/final synchronously fences those sibling authorities in return.
Actual pending work is retained rather than erased. Scan all raw method/account
candidates and aliases before map collapse; ambiguous scope fences conservatively.
No selected conversation/thread or session-list hash supplies account authority.

Both original socket and Tauri core_request expose four closed operations:

```text
reviewAccountSignOut({accountId})
  -> {accountId,accountLabel,userLabel:string|null,
      context:string|null,canSignOut:boolean}
discardAccountSignOut({accountId,context}) -> null
signOutAccount({accountId,context}) -> {accountId,attempt,status}
accountSignOutStatus({attempt}) -> {accountId,attempt,status}
status = pending | acknowledged | unknown
```

Supported view requires safe original userLabel and opaque context; unsupported
view requires both nullable fields explicitly null. Original account label/user
label and fixed local suspension policy are frozen with the context. Final takes
no target/session/user/count/hash/key/cleanup override. The context/attempt never
contains or projects a native proof/read ID. Reserve exact receipt and consume
review synchronously before lifecycle/sibling awaits. Retain original safe labels
and attempt client-wide across remount, account A-B-A, locale/transport change and
lost final response. A known genuine original LoggedOut plus positive original local cleanup,
`auth_required` observation and durable local suspension means acknowledged;
local disabled/disconnected state alone means neither success nor completed sign-out. Pending/unknown are nonretryable.

Status is pure lookup, no RPC, state probe, cleanup, enable or renewal. Discard
removes only exact unused matching context; late old cleanup cannot invalidate a
newer review, change consumed receipt, cancel work or emit an admission notice.
Keep all established pure lookups/cleanup pure, including duplicate/ancestor raw
handling and original scope/classification through socket Operations64/active-ID/
16-capacity rejection replay; no empty sentinel becomes global new authority.

Add narrow accountSignOutInvalidated/account notice once per original
RequestAdmission/account; preserve original delayed-own read/final allowance until
consumed, while a second external admission permanently fences held authority.
The exact issuer-bound local suspension transition belongs to the original final,
not a broad ignore-next-account-event rule. A foreign lifecycle event still vetoes
before publication. Reset/lag/run/support/storage loss drops unused authority.
No unrelated chat/composer/viewer/draft/outbox clearing or global fake cache event.
An admitted final also publishes `accountSignOutStarted` for its original account
before the sign-out worker starts. Cached media uses this notice to revoke its
viewer and player. Sibling requests such as listing media jobs can still emit
`accountSignOutInvalidated` to revoke an unused sign-out review.

## Explicit human interaction

Offer **Sign out this Telegram session** / **Выйти из этого сеанса Telegram** in
the selected account's controls only when exact API/profile/consumer support is
present. Explicit **Read account for sign-out** obtains fresh authority; mount,
focus, locale or account selection never reads automatically. Ready subscription
precedes that read. Do not reuse the existing Remove account or Disable action.

Immutable Review shows original account and user labels plus these effects in
EN/RU: current app session is targeted; local account will be disabled even if
completion cannot be confirmed; successful sign-out removes this plugin's original
local session and captured runtime credentials, reports authentication required,
and keeps Core API/proxy configuration plus cached chats/files/history; other
devices are not targeted; explicit Enable/Login is needed to use it again. Unknown
can leave local session/runtime material; an unknown remote outcome can leave an
authorization active and enabling may resume it. Promise neither history deletion nor
cryptographic erasure; do not call preserved Core settings credentials deleted.

Final **Sign out and disable locally** / **Выйти и отключить локально** is a
separate button. Cancel gets initial focus; Escape cancels/focus returns; Enter
is not a default submit shortcut. No auto-apply or second final while pending.
Success says **Signed out; local session cleared. Sign-in is required; this account
is disabled locally** / **Выход выполнен; локальный сеанс очищен. Требуется вход;
этот аккаунт отключён локально**. This combined success includes the original
Telegram acknowledgement and required local completion. Unknown says sign-out
completion could not be confirmed and this attempt cannot be retried; local cleanup
may be incomplete. Show local disabled/authentication state separately from trusted
Core metadata, without pretending a known remote ACK was lost or cleanup succeeded. A manual Check
only looks up that attempt. Never present offline/disconnected/disabled as remote
sign-out success. Do not automatically open login or another session/device flow.

## Builder sequence and meaningful acceptance

Root focused contract review first, then typed protocol/SDK profile review,
Native/Host plus controlled Accounts lifecycle handoff and independent focused
runtime-boundary review, App/UI and consumer review, concrete closures, coherent
changed-source Actions and first changed EN desktop/RU375 visible captures.
No builder starts from this proposal without root closure. Conformance probes
must never synthesize a reviewed final or sign out a real account: preserve its
existing explicit safe skip for enabled account.sign_out and legacy bogus probes.

Required source/runtime cases include old AccountParams/typed Empty/absent/null
optional ACK compatibility; strict new profile/preview/final/required-null/raw
ancestor/correlation/nonce/ID checks in actual Python Connection+Plugin and Rust
registered paths; actual fresh human self and no cached session authority;
original matching self/preflight plus exactly one raw LogOutRequest; zero reset/
other-device/account-delete/helper/postread/retry/token writes. Verify original
session unlink only after genuine LoggedOut and actual all-sender/SQLite closure;
all required runtime deletes and observed auth_required precede final ACK. Test exact
main-file identity/hardlink/symlink/sidecar/root replacement and same-name ABA, no
foreign entry deletion, no wildcard cleanup/reopen; partial unlink/keyring/status/
directory-sync failure keeps disabled and combined unknown without retrying remote
logout. Empty/known runtime-key subsets, unknown-key refusal, generation replacement
and telegram/settings preservation must use isolated actual secret-store callbacks,
not empty dictionary assertions. Crash/timeout before completion cannot invent ACK. Validate known
LoggedOut with absent/present-empty/bounded token, unknown flags/length/padding/
suffix/overbound/foreign/constructed/unmarked/later bodies and exact request-local
received provenance. Future-token bytes never appear in JSON, logs, receipts,
secrets/session/database writes or later sendCode arguments.

Actual App/Core/Host and Native SDK/MTProtoSender tests must prove durable false
before possible logout bytes; suspension transaction failure sends nothing;
crash after commit cannot auto-start; preflight refusal/loss after suspension
never reenables or invents ACK; existing enable/disable/settings/remove race and
same-value restoration cannot adopt original continuation; direct/generic reviewed
bypass refuses. Verify original lifecycle/control allocation and all account work
fencing, busy without forced deletion/unbounded queue, no unrelated-account effect,
no ordinary supervisor reconnect, and cleanup touches only the original closed session and captured runtime keys,
never Core settings/rows/cache/outbox/other accounts. Acknowledged sender may cease being connected without
revoking its exact transferred terminal receipt; external replacements still veto.

Hold real queue/Pending/first-positive-store/partial/flush and response publication,
caller loss/EOF/logical stop/unknown teardown/process joins; root removal remains
blocked until actual owned release, including refusal/rearm and result transfer.
Check actual shared4/combined64 with all17 families, unused expiry, retained unknown
capacity and exact pure status/late discard across rejected socket queue branches.
Browser cases cover original labels, explicit fresh read/immutable policy Review,
Cancel focus/Escape/no Enter, local disabled notice versus remote outcome, no hidden
login/retry/probe, stable receipt after A-B-A/remount/locale/final-response loss and
visible manual Check at375px. Full CI still requires actual NativeSDKHost and
ProfilePhoto WebKit markers plus both executables; synthetic fixtures cannot
replace those boundary proofs or establish live-account/server behavior.

Conditional on root accepting this AS-C1 corrected cleanup contract,
candidate arithmetic only: new preview plus the missing setter would yield
native110/130 (20 pending), four App operations App148, proposed API1.16/schema16.
Keep verified App144/native108/129/API1.15/schema16 until coherent implementation,
source reviews, cloud gates and visible captures complete. No live sign-out,
account/session/secret/data change, runtime, test, build or dependency action was
performed in preparing this source-only proposal.
