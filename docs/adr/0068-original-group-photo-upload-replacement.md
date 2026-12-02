# ADR0068: original-owned static group photo upload and replacement

Accepted after root contract review and one focused independent source-boundary
review, with the clarifications below, 2026-12-02. Base
`417e7a9cd4a8df78079663081cdf960bf0e6cb1f` is verified main:
App109/nativeTelegram95 of124, API1.7/database-schema15, full Verify46789813386,
public `8178685bfb0f90ea7d8d925466dc0ee2b210b784`. The owner resumed feature
work; this document changes no implementation, protocol file, schema, API version,
UI or verified count. No acceptance result below is claimed to have run.

Set ONE new static current group photo, or replace ONE supported static current
photo, on ADR0067's existing whole private unlinked ordinary supergroup, including
a forum parent. Keep verified removal intact. No basic/migrated/broadcast/public/
linked/giga/mono/community peers, topics, profiles, contacts, historical photos,
video/animation/stickers, albums, group creation or avatar cache is included.
Threads remain separate per platform. This is one original upload review and one
attempt; it is not file-message composition or an outbox operation.

## Accepted foundation and implementation order

**The old seams cannot safely enable a non-null path.** Root accepts the bounded
foundation below; it must exist and pass its focused source review before
dependent upload builders start. A path, stat result,
digest in caller JSON, account-cache location or successful chats.get does not
attest that Core owns the selected source. Do not enable replacement first and
promise to add this boundary later.

The inspected source establishes these concrete constraints:

* `HostHandle`'s ordinary calls converge on `OwnerBarriers::generic_frame`.
  Non-null group.edit_photo paths are file inputs; the generic private-byte
  catalog barrier deliberately rejects managed private sources. Its external
  input observation is negative protection, not an upload grant.
* The private ManagedPermit, prepare/dispatch observer, canonical successful
  settlement and native-source retirement route are for messages.send_file.
  `managed_dispatch.method` is constrained to that method. Calling enqueueFile,
  constructing a dummy SendFile/outbox/echo or inserting a fake positive dispatch
  would violate their actual meaning.
* `VerifiedStageBinding`, the anchored selected `ingress_fs::Source` (the actual
  file-source boundary), StagePublisher, catalog/read scopes and original storage
  binding provide useful existing filesystem ownership. They do not currently
  expose a photo-purpose claim or a source bound to a native photo request.
  Version1 Manifest's Claimed/Consumed Intent is caption/as_file/spoiler.
* Existing JPEG/PNG detection is a prefix hint. Neither App's Rust dependencies
  nor the Telegram plugin provide a complete image decoder for this feature.
  A PNG/JPEG signature is insufficient to offer an exact image review.

Root accepts a purpose-specific managed photo stage, a bounded image
validation/read seam, and the two source/preview protocol methods below as an
additive **API1.8** foundation, preserving existing API1.7 removal. The new Host
source service is a pure local read/transfer, not a pure remote preview. Do not
change the frozen group.edit_photo request/result, group.photo flag or registry
entry. No SQL migration is proposed: the existing managed_source/publication
metadata can represent a retained source without an outbox or managed_dispatch.
Its typed source/publication/restore/catalog readers must explicitly understand
the photo purpose. Manifest version2 refers ONLY to the embedded photo manifest.
Keep SQL publication.version, Ready-retirement/retained journal versions and the
descriptive outer identity Record.version at1, as their existing CHECKs require.
Extend their strict embedded manifest/source-intent union, including capacity's
currently SendFile-only request reconstruction. Do not propagate manifest2 into
SQL/envelope version fields, reinterpret a photo as SendFile, or manufacture a
dispatch/outbox/receipt. If another SQL invariant cannot represent this honest
source, return to root; do not silently migrate or loosen existing checks.

Implementation order is protocol/SDK foundation first, then the actual Core
photo stage/decoder/Host ownership foundation and its focused boundary review,
then dependent Native/App/UI builders. No upload capability is activated by a
schema-only or source-only checkpoint. This acceptance authorizes source changes
and the exact decoder choice below; local runtime/tests/builds/dependency installs
remain disallowed, and the full runtime gate remains combined Actions.

## Pinned primary evidence and its limits

Telethon1.46.0/layer233 TL and generated constructors give:

```text
upload.saveFilePart#b304a621(file_id:long,file_part:int,bytes:bytes) -> Bool
inputFile#f52ff27f(id:long,parts:int,name:string,md5_checksum:string)
inputChatUploadedPhoto#bdcdaec0(flags,
  file?:InputFile,video?:InputFile,video_start_ts?:double,video_emoji_markup?:VideoSize)
channels.editPhoto#f12e57c9(channel:InputChannel,photo:InputChatPhoto) -> Updates
messageActionChatEditPhoto#7fcb13a8(photo:Photo)
```

The [uploaded-photo constructor](https://core.telegram.org/constructor/inputChatUploadedPhoto)
uses uploaded file parts. [saveFilePart](https://core.telegram.org/method/upload.saveFilePart)
saves temporary input for a subsequent method; it does not change the group photo.
[channels.editPhoto](https://core.telegram.org/method/channels.editPhoto) is the
visible mutation. There is no source digest, random_id, server CAS or request
incarnation in that final request. A returned InputFile is not a photo ID or a
group-photo receipt. Live pages may describe another layer; pinned sources win.

Pinned Telethon's
[upload loop](https://codeberg.org/Lonami/Telethon/src/tag/v1.46.0/telethon/client/uploads.py)
uses <=512KiB parts, switches to SaveBigFilePart above10MiB, computes MD5 for
small files and returns InputSizedFile, an InputFile subclass. It accepts a held
stream but treats each part result by truthiness. The general client call path
also has configured RPC retry/flood handling. Reuse its inspected protocol
mechanics, not its truthiness, implicit handle reuse or high-level helper.
Its documentation describes uploaded handles as temporary, usable for less than
a day; it does not establish a renewable600s authority or exact expiry guarantee.

Pinned official Desktop `c263e5aaf90b30ae928c9d053296b569165cdc75`
[UserpicButton](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/ui/controls/userpic_button.cpp#L306)
opens the profile photo/media editor with an aspect-preserving crop before a
chosen image is adopted. Its edit-peer save path takes that image and calls
PeerPhoto::upload. [PreparePeerPhoto](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_peer_photo.cpp#L59)
encodes the prepared QImage as JPEG quality87 and makes local scaled thumbnails;
[ready](https://github.com/telegramdesktop/tdesktop/blob/c263e5aaf90b30ae928c9d053296b569165cdc75/Telegram/SourceFiles/api/api_peer_photo.cpp#L758)
sends channels.EditPhoto with InputChatUploadedPhoto then applies Updates.
Desktop therefore does not prove that choosing arbitrary original bytes means
uploading those same bytes. This bounded subset instead requires an already
square image, displays its full exact staged contents, and never crops/reencodes.
Server processing remains possible and must be stated honestly.

Private primary copies include the TL/generated upload and channels requests,
Telethon upload/InputSizedFile/call code, Desktop chooser/editor handoff and photo
uploader, and official constructor/method pages. Their exact URLs, pin, hashes and
copied-cache provenance remain in the private research batch. No private paths,
identities or raw source dump belong in this document or public fixtures.

## Small supported image and original local selection

The initial image subset is deliberately **static opaque RGB8 PNG, square,
160..1024 pixels per side, 1..1,048,576 bytes**. This is a local supported subset,
not a claim that Telegram guarantees acceptance for every such image. Reuse the
existing PNG capability; JPEG and broader PNG variants remain honestly unsupported
until separately scoped. No conversion button, cropper, auto-orientation or
implicit fallback is part of this action.

Require a complete bounded decode before ready/review: PNG signature, valid CRCs,
one IHDR (8-bit truecolour type2, compression/filter0, noninterlaced), 1..16
contiguous IDAT chunks, one terminal IEND, no ancillary/unknown chunks, no trailing
data and no APNG. Bound both compressed input and zlib output; require exactly
height*(1+3*width) scanline bytes, supported row filters0..4, successful full pixel
reconstruction and no second/trailing compressed stream. Decoded pixels<=1,048,576
and raw RGB<=3MiB. Reject truncated/polyglot/bomb/metadata/colour-profile/alpha/
orientation forms rather than relying on an HTML image element's partial decode.
Use the already locked pure Rust `png`0.18.1 decoder in Core, without adding a
broad image stack, Python image package, transforms or reencoding. Its configured
internal limit is8MiB; independently check compressed input<=1MiB, dimensions,
output_buffer_size and exact RGB output<=3MiB BEFORE allocating the caller's
output. Use identity transformations, checksum verification, full frame decoding
and finish. The library limit does not cover caller allocations. A strict bounded
container/CRC and zlib-completion check must additionally enforce this subset and
exact stream consumption; no hand-written pixel/filter decoder or permissive PNG
parser substitutes. Bound any raw scanline validation buffer to
height*(1+3*width)+1 and reject excess/incomplete/trailing streams. The shared
copy/full-verification admission also covers this work. Tests must prove complete
reconstruction and limits, not merely a recognized header.

Core fully decodes before ready and before publishing the final immutable byte
snapshot. Native verifies the genuine parent-bound source response, exact source
descriptor, length and SHA256 over that snapshot; it does not implement a second
image decoder or stat/open a path. Only the private Core permit attests the
completed Core validation. Caller-supplied image metadata/digests cannot do so.
This initial subset deliberately leaves JPEG, alpha/ancillary PNG and cropping
unfinished; do not describe it as complete photo-upload parity.
[Decoder limits](https://docs.rs/png/0.18.1/png/struct.Decoder.html),
[complete frame/finish](https://docs.rs/png/0.18.1/png/struct.Reader.html).

An explicit Choose image action uses the EXISTING OpenFileDialog provider and
Open/Save reservation, authenticated singleton local-file response and chooser
uncertainty rules. No chooser on modal open, Check, refresh, submit or recovery.
Capture original account/plugin/birth/group/thread and revocation before opening;
do not retain a storage lease across the human dialog. After the genuine callback,
reacquire only that original binding. Use the actual ingress Source no-follow
ancestry/private-root/mount/type/single-link/open-descriptor checks, original
fingerprint and SHA256 while StagePublisher makes one private immutable copy.
Do not treat the URI as an inode-at-click guarantee. Original user bytes remain
untouched. No renderer path, URL, clipboard, drag payload or remote download is
an alternative selection source.

Photo selection is separate from FileStage and the message composer. Reuse the
actual ingress jobs, one global copy/full-verification scan, StagePublisher
allocation serialization, catalog protection and account storage drain. Its
byte-bearing resources join the SAME16 slots/8GiB total/4GiB per-account budget,
not a second quota. Photo1MiB is an additional per-source ceiling. Existing256
managed owner records and bounded metadata/catalog ceilings also apply. No live
eviction, unbounded selections or independent upload/copy pool.

The local manifest is a strict version2 **photo-purpose variant** with
EXACT existing version/stage_id/client_id/scope/created/name/size/format/
fingerprint/sha256 fields plus `purpose:"group_photo"`,
`image:{format:"png_rgb8_square_v1",width:int,height:int}`, and `phase`:

```text
"ready" | {"claimed":{attempt_id:string,operation:"set"|"replace"}}
        | {"consumed":{attempt_id:string,operation:"set"|"replace"}} | "discarded"
```

All fields are required; the outer format is exactly "png" and scope.topic is
required literal null; IDs use existing
random128-bit lowercase-hex validation, with stage/client/attempt distinct. Exact
original account/plugin/birth/chat and deterministic uploads/stage/bytes location
remain mandatory. Bound manifest<=64KiB. Preserve version1 SendFile byte format,
caption Intent, parsing and semantics unchanged. Older binaries must fail closed
on version2; they must never offer one to enqueueFile or infer a freed charge.

Before final native source exposure, a known-durable photo claim and checked
FULL-synchronous publication/managed_source registration must bind the original
source identity, attempt and exact canonical group-photo intent. Use the same
writer/negative-source barriers and no-clobber/fsync/phase replacement ownership;
no IO under the SQL writer. Source intent is a closed tagged object
`{kind:"group_photo",attempt_id,operation,account_id,chat_id,path}`. No outbox,
echo, message, managed_dispatch or managed_sent_receipt is created. This is an
honest Source with retained/unsettled lifetime, not a SendFile settlement.
Lost/uncertain claim or Source commit means no native frame and no restored ready.
Recovered claims/consumed/source records grant only negative protection, never
read, upload, replay, proof or source-release authority.

Ready stages that have never been exposed may use the existing explicit Ready
discard proofs only after that path is extended to understand photo purpose and
prove no references/live readers/claim. Preserve all claimed/consumed/uncertain
bytes, source rows, metadata inode negatives and charges after success, refusal,
cancel, unknown, row deletion or restart. No existing send.file.source_release
promise, Empty photo response, temporary upload expiry, process exit or receipt
permits cleanup. Automatic Source retirement must not select these sources.
The real product ceiling is16 retained copies across both features; show that
limit honestly. This ADR does not broaden physical release or weaken retention.

## API1.8 source and pure preview foundation

These accepted contracts require separate foundation implementation; this ADR
itself edits no registry/schema/SDK. Every
object below is closed and fully required; duplicate/unknown fields, coercions,
bad IDs/lengths and missing nullable fields fail. Native success for the final
frozen method remains literal `{}`. Required new rows:

```text
group.preview_photo({account_id,chat_id,path:string}) -> {
  context:string, title:string, kind:"supergroup", current:"present"|"absent",
  operation:"replace"|"set", source:{size:int,sha256:string,
    format:"png_rgb8_square_v1",width:int,height:int}
}
core_to_plugin; capability group.photo.upload; timeout_seconds=60; progress=false

sources.group_photo({account_id,parent_request_id:int}) -> {
  path:string, source:{size:int,sha256:string,format:"png_rgb8_square_v1",
    width:int,height:int},
  review_context:string|null, bytes_base64:string|null, remaining_ms:int
}
plugin_to_core; capability group.photo.upload; timeout_seconds=30; progress=false
```

Exact scalar bounds apply to every occurrence of these fields: source size is a
strict integer1..1048576; SHA256 is exactly64 lowercase hex characters; width and
height are strict integers160..1024 and equal; format is the stated literal.
Native preview context/review_context is a new random128-bit lowercase32hex token.
Safe fresh title is nonblank UTF-8<=32KiB, with no control/bidi/unpaired characters.
Path is exact canonical Core-owned UTF-8<=4096 bytes with no NUL; it is compared
literally to the permit, never normalized or treated as authority by Native.
parent_request_id is a strict integer1..i64::MAX (never bool/string/float).
remaining_ms is a strict integer1..600000. Canonical padded standard base64 has
no whitespace and <=1398104 ASCII bytes; its decoded length must equal source.size.
The entire source result is <=1572864 bytes and preview result <=128KiB.
Preview source results require BOTH nullable fields explicitly null; final source
results require BOTH non-null with the captured native context and exact bytes.
Phase comes only from the actual parent method/permit, never from caller JSON.

`parent_request_id` is the actual current JSON-RPC RequestContext's positive host
request ID, not an App attempt ID or a raw input accepted as authority. Scope the
lookup to the actual original initialized plugin connection/account interval and
its still-live tracked parent request. A nonserialized, non-Clone, Core-minted
PhotoSourcePermit, created only from the actual original verified managed photo
stage, must be attached to that parent Pending at actual writer publication.
Generic raw/typed calls cannot manufacture a permit. The body of either method,
including an equal path/digest, cannot populate this registry.

Authorization lookup requires the still-live original Pending and its actual
connection/account interval. Resource ownership must OUTLIVE removal of that
Pending entry: move the same private owner into a bounded original-connection
actual-work/drain record on timeout/caller loss, without creating new authority.
Pending.drop, oneshot completion, a serialized error or callback-response write
is never proof that Native/callback work settled. Retain the same FD/stage/read/
storage resources and actual job charge until tracked original work completion
(including late completion) or proven original process-scope drain AND all Core
callback tasks settle. A missing completion remains retained/draining, not a
current-owner fallback or an inferred release. Do not hold the supervisor actor
or SQL writer while awaiting source IO/callbacks, or recursively acquire the
settings lane; callbacks are child work of the already admitted actual parent.

For group.preview_photo, the host service returns the permit's original descriptor
and deterministic real managed path, review_context=null and bytes_base64=null.
It performs no source transfer or Telegram upload. For group.edit_photo it returns
the SAME descriptor/path, the exact native context from that preview, and canonical
base64 of the entire held original source (decoded length<=1MiB). The actual Core
parent job re-verifies exact owner, full manifest/source identity, fingerprint,
SHA256, complete image and EOF before publishing any bytes. It retains the SAME
read-only file descriptor, stage exclusion/read scope, original storage binding,
source reservation and directory ownership through native upload, final mutation,
postread and actual completion. Source callbacks use that held parent resource;
they do not recursively enter another settings/native job, reacquire a path or
open a caller-supplied source.

Allow at most ONE callback admission per original parent/phase, with one bounded
response (<=1.5MiB encoded), no range/fanout/rewind/retry service. Reject generic,
foreign, expired, missing, completed, cancelled or reused parents and unequal
method/account/thread/path/context/descriptor before file IO. The final callback
can start only after the actual durable photo claim. A lost callback response
consumes its exposure; it cannot be fetched again. The parent owns callback work
and drains it even when its waiter or native process goes away.

**Native never opens or stats group.preview_photo/group.edit_photo path.** It
first requires this source callback, validates its actual correlated result and
exact path/descriptor equality, then uses only its bounded immutable bytes for
the final attempt. All physical-stage identity/fingerprint/manifest/image checks
must finish BEFORE publishing that snapshot. After transfer, the immutable
snapshot, not a reopenable filesystem path, is Native's payload source. Later
checks there validate the SAME bytes/length/digest and original owner/deadline.
Core retains the physical stage and its negative protections, but a held FD does
not magically report later filesystem changes to Native. This protocol has no
second source callback or final filesystem authorization: do not claim such a
check occurs. A later disk change cannot substitute bytes into this attempt;
any future attempt must independently reverify its stage and refuse drift. Paths outside the original account's private managed uploads,
symlinks (including ancestors), FIFOs/devices, another stage/account/cache or
arbitrary host paths cannot yield a permit or a source read. Even a raw call with
a syntactically valid local path and an old proof is denied without opening it.
This is actual Core-owned byte transfer, not a claimed secure-path attestation.
The shared catalog's generic-file deny stays intact; add only this private
photo-permit publication route, never a generic managed-path exception.

Pin both actual method rows/directions/timeouts/capabilities and API handshake;
host and plugin must advertise/receive compatible major1/minor>=8. Keep
group.photo=true and chat.get=true for the original removal gates. Upload additionally
requires exact capability object:

```json
{"group.photo.upload":{"source":"host_bytes_v1","image":"png_rgb8_square_v1","max_bytes":1048576}}
```

Only the exact closed three-field object grants this subset. Missing/false/true,
malformed/unknown source or image values, wrong literal types/limits or extra
capability keys give no upload authority. Existing unrelated capabilities retain
their policies.
No send.file/source_release dependency or mutation capability is inferred from
read support. Mixed1.7 peers retain removal and read-only state, with upload
unavailable. Advertising1.8 without the actual source service/private permit,
native/App/UI support and decoder cannot enable the action. Current API1.7,
database-schema15 and verified counts remain unchanged by this contract.

No photo extension is added to Conversation.ext: ADR0067's strict group_photo
object stays exactly as verified. Pure preview carries the new original upload
observation/source binding; it cannot return read-only/capacity data as a proof.
Failed preview does not renew or repair an old removal/upload context.

## Original observation, shared ninth family and bounded600s admission

Reuse EVERY ADR0067 whole-group/input/self/classification/received-rights check,
bounded actual-receive mask provenance, complete settings counterpart comparison
and full compact/photo validation. The creator/coherent self change_info admin
subset remains; ordinary/default rights or another admin bit are insufficient.
Require actual chat.get/group.photo plus the new upload support, original
persisted same-account kind=group row/topic=null and safe fresh human title.

Preview receives fresh full self, GetFullChannel and targeted current-self
GetParticipant in the same original guard. Its old-photo facts are either the
ENTIRE supported immutable static present observation from ADR0067 or the exact
coherent ChatPhotoEmpty/PhotoEmpty absence (including validated PhotoEmpty id).
Mixed/incoherent/unsupported/video/foreign/missing facts never mean absent. The
present observation binds operation=replace; absence binds operation=set. No
mutation proof is issued by the old absent readGroupPhoto path. Store exact
original source descriptor and local stage identity with original group/photo/
owner/settings facts. No downloaded current avatar is needed.

Upload contexts and receipts are variants of the SAME ninth photo family, not a
tenth family or extra64. Keep shared count/prune/collision/revoke/close/cleanup
coverage and combined64 in native, App and CoreClient ledgers. No live eviction
or replacement of pending/unknown receipts; at capacity refuse a new review or
attempt without uploading. A review registry retains metadata only, no FD,
flock/storage lease, byte payload or current-owner replacement.

Use the SAME actual4 settings App jobs, nonwaiting account lane, whole-thread
lock, AccountStorageObservation/binding; SAME actual native4/plugin pool/account
sync_lock and shutdown drain. Local selection/copy uses existing ingress jobs
and the shared allocator; no new pool is added. Do not hold group/network locks
through the human chooser/review. Hold actual slots/lane/thread/storage/source
ownership from admitted preview/submission to real settlement, not outer timeout.
Source callback work belongs to its actual admitted parent and cannot bypass4.

**Consumer integration clarification (2026-12-02):** a successful pure preview
releases its actual FD/flock/StageReadScope/storage lease and Actual4/account/
thread guards only AFTER that preview parent and every callback have really
settled. None survives through the human review wait. The opaque Core PhotoReview
must retain only sealed metadata: original producer/account interval and lease-free
storage observation/generation, exact original stage/client/account/chat identity
and descriptor, actual validated native context and original deadline. A Ready
source owner embedded in this review would violate the metadata-only rule above.

At final admission Core rebinds ONLY the captured original storage observation,
fully verifies the SAME sealed original stage/manifest/bytes/image/EOF and refuses
any drift before its durable claim/FULL Source registration. That final parent
then holds the SAME verified descriptor/flock/storage/read/source/work owner
continuously through actual native work and callback settlement. This permitted
Core verification at the boundary between actual preview and final jobs is not
Native opening a path, current-owner recapture, recovered-metadata authority or
a post-transfer filesystem feedback channel. Do not carry preview resource
leases across human time to avoid this verification.

PhotoOrigin remains opaque and nonserialized; a borrowed reference may supply
original connection/storage facts to a deliberate new pure preview of the SAME
still-Ready selection without recapturing a current owner. It alone grants no
source IO or mutation authority. Each actual parent still receives its own
non-Clone PhotoSourcePermit minted from a genuine verified resource. Claimed or
consumed stages can never regain Ready/read/upload authority. Recovered records
cannot reconstruct this live selection or opaque review.

Removal's original60s lifetime and omitted-path behavior remain EXACTLY unchanged.
For upload only, start a fixed **600,000ms** deadline at ORIGINAL pure preview
admission in App/Core BEFORE lock wait/local verification/network. Stage selection
does not start a mutation proof; no upload InputFile exists during review. The
production App passes this ORIGINAL admission deadline into Core before any
local verification IO; Core clamps it to no later than its own admission+600s,
never constructs a replacement now+600s after App verification. Expired admission
refuses before new IO/publication. A convenience fixture entry must not replace
this production original-deadline handoff. Native
starts its preview clock before any await. The preview host callback reports positive
remaining_ms<=600000, floored from that original deadline. Native clamps the proof
to its own PREVIEW request-admission instant plus that preview budget (not callback
receipt time). On the final parent callback, clamp again to the MINIMUM of that
stored proof deadline and FINAL request-admission instant plus its current Host
remaining_ms. Never add a later remaining budget to the original preview instant
(which double-counts elapsed review time), to callback receipt time, or to a new600s.
Both original request-admission anchors precede their callback awaits, so these
clamps cannot widen the Host deadline. The preview RPC itself still has its
shorter60s operation timeout; that is separate from the stored600s proof budget.
Submission, source
verification, <=8 sequential128KiB part writes, final preflight, one final write
and postread must finish within that ORIGINAL600s; no fresh600 on submit.

This bound fits the explicitly small source and temporary InputFile used
immediately in the same attempt, instead of assuming long arbitrary file IO can
finish in the removal60s. It grants no guaranteed network throughput or upload
handle lifetime. No deadline is extended by progress, successful part, retry,
source rehash, new proof, refresh or600s registry timeout. Expiry prevents the
final write; after possible final dispatch it preserves unknown. A user who took
too long must deliberately obtain a new review, with no automatic upload/review.

All ADR0067 invalidators remain bidirectional across all NINE families:
chats.get/set_flags/set_auto_delete, group.edit_title/about/photo/set_slow_mode/
invite_link/set_permissions, contacts.list, members.preview_invite/invite/
preview_ban/ban/preview_admin/set_admin and join_requests.list/preview_answer/
answer. Admitted group.preview_photo also invalidates them; local selection,
explicit refresh/navigation/account/group/topic/run/support/expiry changes revoke
the UI review and its contexts. The internal source callback/preflight/postread
neither calls public refresh nor issues sibling proofs. Submission consumes only
its exact selected proof BEFORE sibling invalidation; its detached facts belong
only to its actual job. Never heal one from a new owner or independently received
event. Preserve harmless drafts and all retained uncertain receipts.

Pin original account/client/plugin/work/run/initialize API/schema/caps/methods,
self, storage/row birth, scope, safe labels, group/rights/settings/full old photo,
stage/source descriptor, coordination epoch and original admission. Recheck that
owner around EVERY await, adoption and owned DB operation. Caller loss before a
remote part prevents it; loss after a part but before the final write vetoes that
write. Reconnect/stop/remove/recreate/self/caps/storage/client/row loss revokes
authority and drains real work. No early slot/source/lease release, path reopen,
new-account fallback or owner/event repair.

## Temporary upload, one final mutation and exact new identity

The final frozen request is still:

```text
group.edit_photo({account_id,chat_id,path:original_managed_path}) -> Empty
group.photo; timeout_seconds=600; progress=true
```

EXACT raw keys account_id/chat_id/path authorize this new branch only with a
successful original parent-bound source callback AND the one-use native preview
proof it supplies. Preserve raw presence before SDK optional decoding. Omitted
path still invokes the verified two-key removal subset; literal null is still
unsupported, never removal. Empty/nonstring path, aliases, caption/crop/source/
digest/context/body/force/dry_run/topic/extra keys are refused before file/network
work. Do not smuggle the new contract through the frozen open DTO's extra keys.

Before the first SaveFilePart, validate the entire returned immutable bytes,
length/SHA256/image against the original reviewed descriptor. Obtain genuinely
fresh complete original self/group/participant/settings/old-photo observations
and compare ALL captured facts. Refuse drift or expiry, including an old file
reference/thumbnail/size vector change or absent-to-present change. No refresh of
the old photo, source substitution, changed operation or retargeting is adopted.

Use one fresh unpredictable signed64 file_id, 128KiB parts, strictly ordered
indices0..ceil(size/part_size)-1, exact contiguous bytes (no padding), at most8
SaveFilePart invocations. Await each once and require exact literal bool True;
false/1/dict/truthy/unsupported/malformed/lost ACK stops the upload. Compute the
protocol MD5 over those exact bytes plus independent SHA256/length confirmation.
Construct exact InputFile with that id, exact parts, fixed safe transport name
`group-photo.png` and lowercase32hex MD5. Do not accept an external/old handle,
InputFileBig/InputSizedFile stand-in, caller file_id or inferred filename.

Set request_retries=0,connection_retries=0,auto_reconnect=false,
flood_sleep_threshold=0 for the actual client. No automatic application chunk
retry, migration/flood wait retry, upload restart, high-level upload_file/edit
helper, stale InputFile refresh or alternative method. Transport-level MTProto
acknowledgement/retransmission is not a second application invocation; do not
claim that the underlying transport never retransmits packets.

After all part ACKs, AGAIN freshly read original full self/group/participant and
compare ALL original preservation/old-photo facts immediately before final write;
the upload interval is not a rights/photo freshness guarantee. Check original
owner/deadline/caller and the SAME transferred immutable source snapshot's exact
length/descriptor/digest again. This is not a new Core filesystem fingerprint
check after transfer; no such channel exists in this one-callback contract. If changed or expired,
do not send a final write; temporary remote chunks may remain. Then invoke exactly
ONE raw channels.EditPhotoRequest with ORIGINAL InputChannel and exact
InputChatUploadedPhoto(file=that InputFile), with video/video_start_ts/
video_emoji_markup ABSENT. No history/profile/basic-group/sendMedia/UploadMedia,
second final mutation, rollback, repair, cache write, returned update ingestion,
fabricated service message, outbox, restart replay or fallback follows.

Final RPC ACK must be exact bounded pinned Updates/UpdatesCombined from THAT
invocation, with ADR0067's full strict envelope/member/identity validation and
limits. Additionally require positive **new photo identity in that ACK**: at
least one exact target Channel with supported static ChatPhoto, or one exact
target UpdateNewChannelMessage/MessageService/MessageActionChatEditPhoto carrying
a supported full Photo. Every supplied target photo observation must agree on
positive signed64 photo id/DC; for replace the id must differ from the original.
Validate entire supported full/compact photo facts and target Channel preservation
where available. A target service message requires original PeerChannel, exact
from_id=PeerUser(original self), unique positive message id/date and valid PTS.
There may be at most one such target photo service message. Conflicting/duplicate/
foreign target evidence, removal/video/unsupported photo or another actor means
unknown. Unrelated valid entries grant no identity. A bare UpdateChannel, empty
rich envelope or short form provides no new-photo identity and is insufficient
for this narrower upload subset. Telegram does NOT promise this evidence in every
valid response: a valid server mutation outside this subset is unknown, not
fabricated success. Do not fetch history or await a later own event to repair it.

After valid ACK with new identity, ALWAYS perform genuinely new full get_me,
GetFullChannel and targeted self GetParticipant within original lifetime/ownership.
Require a coherent supported static full/compact current photo whose id/DC equal
the ACK's new identity, plus ALL original identity/classification/title/about/
creator/received-role/rights/defaults/slow/TTL/notification preservation. Compare
all new full/compact fields also supplied in the ACK, including presence/absence
and exact file_reference/size/thumbnail facts; no hidden reference refresh.
Reject missing/foreign/malformed/partial/permission-lost/video/empty/other-photo
post-state. Original photo fields are the deliberately changed counterpart;
everything else retains ADR0067's preservation rules and bounds.

Only valid original source + ACK new identity + exact fresh preserved post-state
emits `{}` (App literal null). Success means “Telegram acknowledged the upload;
a fresh group read shows the acknowledged new current photo.” It does not prove
byte equality with Telegram's transformed/resized output, exact visual crop on
every client, isolation, sole causation or no later administrator change. No
photo download/byte comparison, false SHA256-to-photo-id mapping or CAS is added.

## Dispatch classes, completion and permanent uncertainty

Selection, validation, source preview and group preview are pure local/read work;
none uploads a remote part or changes a group photo. Submit is nonreplayable
from its first possible SaveFilePart. Track actual native phases separately:
before_remote, upload_only, final_possible, acknowledged. Progress counts only
actual successfully ACKed part bytes, with original request correlation;100%
upload does not mean the final write or readback succeeded. Do not invent progress
on the old removal path.

A settled native failure with a proven never-sent final request can say the group
photo was not changed by THIS attempt, while warning that temporary uploaded bytes
may remain. It consumes the attempt and never offers retry. To distinguish that
from a lost whole-RPC response, the API1.8 foundation adds only this
closed optional native error detail on an actual correlated error response:

```json
{"group_photo_upload":{"version":1,"phase":"before_remote","final_dispatched":false,"retry_safe":false}}
```

phase is exactly before_remote or upload_only. This detail may be emitted only
by the actual photo job after its source/chunk tasks settle and it proves no final
invocation began. It is not accepted from caller params or a later event; invalid,
missing or contradictory detail grants no pre-final certainty. Standard errors
and unrelated decoders stay unchanged. Genuine exact final rights/private/identity
denials and CHAT_NOT_MODIFIED remain definite refusals, never equal-image success.

From possible final dispatch: malformed/lost/short/conflicting ACK, missing new
identity, timeout/cancel/disconnect, original-owner/deadline loss, readback failure
or preservation drift is permanent outcome_unknown/retry_safe:false, even after
a valid ACK. A lost outer native RPC after possible dispatch is conservatively
unknown because Core cannot infer that it stopped at upload_only. Later new/old/
absent photos, own events, successful refresh or source closure cannot upgrade
that receipt, recreate proof or automatically submit anything.

Actual source/part/final/readback/callback tasks settle before actual completion
releases native/App permits, account lane/thread lock, storage/source/read scopes.
An outer timeout, cancelled caller, progress event or serialized error is not
such settlement. Keep owned pending/unknown receipt and old source protection
during drain. No source-release/FS retirement observation is minted from this
operation, including on acknowledged success.

## Exact original App review and restrained UI

The accepted new App selection surface belongs to the source foundation and
must not be implemented through the old SendFile/outbox route. Exact closed
contracts (all nullable fields REQUIRED on both transports):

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
  Promise<{selection:string,offset:number,total:number,bytesBase64:string,eof:boolean}>;
previewGroupPhotoUpload({thread:Thread,selection:string}):Promise<{
  thread:Thread,selection:string,context:string,title:string,
  kind:"supergroup",current:"present"|"absent",operation:"replace"|"set",
  name:string,size:number,width:number,height:number}>;
uploadGroupPhoto({thread:Thread,selection:string,context:string}):Promise<null>;
```

thread.topicId is required null. selection and App context are independently
minted random128-bit lowercase32hex tokens; the App context is not the native
review_context. Name is the original sanitized nonblank UTF-8 basename<=255bytes,
never a path. Ready size/width/height obey the source bounds above; absent nullable
metadata stays literal null and is never defaulted into evidence. Image result
selection must match the requested selection, offset/total are strict bounded
integers0..1048576, length1..65536, and exact decoded byte length/eof must agree
with the requested range and total. Preview result<=128KiB; selection<=64KiB.
error is a safe static machine code<=64ASCII bytes (letters/digits/underscore),
never raw plugin/filesystem text; unknown codes render a generic failure. Tokens/requestKey are opaque bounded current
session identifiers, requestKey<=128 safe ASCII bytes and selected IDs<=256 bytes;
use existing receipt-first requestKey behavior: a repeated selection request reads
its original receipt and never reopens a chooser. Keep at most16 photo selections
within the shared byte slots and at most4096 session request keys shared with
existing chooser receipts; do not evict a live chooser/uncertainty. get returns
only the matching original receipt, not a new job. No cross-session key recovery
creates positive authority. Mutation operations are nonreplayable; cancel/discard
act only on their proven original phase and never cancel a group mutation.

The image-read method is a pure original-owned held-descriptor read of that
selected stage, offset integral>=0,length1..65536, offset+length<=size. It returns
only that exact bounded range, canonical base64 and correct total/eof, with
result<=128KiB. Use the shared counted file-source/read/storage machinery, no
renderer path or cache access. Renderer assembles at most1MiB for this exact
selection/revision, displays all pixels in an object-fit:contain square from a
local non-network blob and revokes it on close/change. No native path/ID/hash,
source permit/context, bytes or raw errors enter logs, receipt text or filenames.
Only bounded image bytes cross this dedicated display result. The full image
must load/decode before confirmation is enabled; UI failure grants no authority.

Opening settings keeps the existing Group photo removal panel and Check behavior.
Add an explicit Choose image control with the supported square PNG/size guidance.
Selection only stages and shows the chosen exact full image; no automatic native
preview/upload/edit follows selection or Check. A separate Review upload action
performs the pure new preview. Its ONE immutable named review displays original
human account/group labels, selected full image/name/dimensions/size and explicit
Set photo or Replace current photo. Do not fetch/crop the old image or substitute
the cached avatar as proof. Explain that the selected bytes are uploaded without
local cropping and Telegram may process the image. Explicit Set/Replace submits
that exact original thread/selection/context/operation/review revision.

Cancel is initially focused; Escape closes before submit. Literal safe labels,
RU/EN keyboard/focus restoration, desktop/375px geometry and usable hit areas
remain required. Never implicitly retarget, renew, reread original user file,
reopen chooser, crop, rotate, reencode or replace a selection under the review.
Changes revoke/close review; harmless selected-image draft may remain but a new
explicit Review is required. Preserve message/file/contact/group-setting drafts.
Busy blocks duplicate/account-affecting actions until ACTUAL settlement. Receipt
labels remain those originally captured through rename/navigation/A→B→A.

Extend the SAME combined64 CoreClient safe receipt variants with set/replace,
attempt/thread/original human labels, pending/acknowledged/refused/unknown and a
safe upload-only notice. No payload/path/photo ID/digest/proof in rendered receipt.
Only acknowledged/refused may be evicted; unknown/pending survive refresh/remount/
reconnect. Both transports require literal null success; undefined/missing/object/
truthy/false or lost possible-dispatch reply is unknown. A separate deliberate
new-action acknowledgement plus fresh preview is required after unknown; never
label it Retry. Read-only/unsupported image/source/API/capacity failures explain
why an upload is unavailable without changing verified removal.

## Focused synthetic acceptance after root decision

Root has read/reviewed the source foundation, purpose/lifetime boundary, exact
decoder choice, phase-specific fixed original600s and ACK causality limits.
Independent source findings about snapshot versus filesystem checks and embedded
manifest2 versus outer SQL/envelope1 are resolved explicitly above. Protocol/SDK
foundation may start; actual Core ownership foundation and its source review must
close before dependent Native/App/UI upload builders. Do not promote counts from
this contract or an unactivated foundation. One coherent accepted implementation batch
then receives the required same-source cloud Verify gate.

Meaningful synthetic sources must include actual selected private regular files
through the real dialog/Source/StagePublisher and real held descriptor/catalog/
storage machinery; real isolated native helpers exercise source callback/frame
publication and delayed settlement. A mocked boolean “managed” or fabricated
digest/owner/FD-close flag cannot establish the boundary. Source checks cover:

* Exact omitted/raw-null/non-null path dispatch before SDK defaults; canonical
  two-key removal unchanged; upload exact3 keys; rejected source/body/crop/extra
  keys and coercions. A raw arbitrary host/cache/private path, symlink ancestor/
  leaf, FIFO/device/hardlink, alias, foreign account, forged parent ID or fake
  descriptor must cause ZERO source payload reads and ZERO remote writes.
* Genuine singleton chooser; lost/wrong sender/handle/revoked/late callbacks;
  original inode change/rename/mount/root substitution; exact copied digest/image;
  incomplete publication/fsync/claim/Source commit, malformed version2/duplicates/
  missing topic:null, embedded photo-manifest2 versus unchanged outer SQL/
  publication/journal/identity version1, source-purpose isolation and unchanged
  version1 SendFile manifests.
  No composer/outbox/echo/managed_dispatch row may be manufactured.
* Complete valid PNG controls with distinct visible quadrants/edges and valid
  filters, malformed CRC/chunk/scanline/zlib/EOF/animation/alpha/metadata/size/
  dimensions/bomb fixtures; pixel identity between exact staged display bytes and
  exact concatenated SaveFilePart bytes. Never assert equality to server output.
* Actual permit creation vs generic raw/typed caller JSON, same connection/
  request/account/thread/path/descriptor/context matching, preview required nulls,
  final required bytes, duplicate/lost callback, stale/foreign parent and no
  future file access. Physical manifest/fingerprint/digest/image drift before
  snapshot publication must veto transfer/final write; after transfer, any change
  to the immutable snapshot/descriptor or original owner/deadline vetoes final.
  A changed physical pathname cannot replace the transferred snapshot and grants
  no future read/attempt. Do not invent later Native filesystem observation.
  Final actual worker retains FD/source/storage beyond Pending removal until all
  delayed Native/callback/postread work settles or original process drain proves
  closure after caller drop/shutdown; late-completion and stuck-parent cases
  must exercise that actual ownership, not a serialized completion boolean.
* Shared16/byte/256/metadata ceilings, negative catalog unions, mixed file/photo
  sources, account teardown and restart retention; no source_release/cold replay/
  retirement grant. Shared settings/native4, lane/thread/sync_lock/drain; no fifth
  job or callback recursion deadlock. All nine-family64 invalidators BOTH ways,
  collisions/capacity and fixed original expiry including a slow upload. No
  renewed600 on submit/progress/part/read; removal stays original60.
* Whole ordinary private supergroup/forum and genuine self change_info subset;
  all excluded identities/roles, received-mask provenance and every preservation
  field. Present full compact original fields/absence, file-reference/size drift,
  unrelated old proof, unsupported video, stale source and new-owner/event repair
  all fail honestly. No absent removal proof is repurposed as upload authority.
* 1..8 exact raw parts, each invoked once, exact bool ACK, MD5 versus SHA256 roles,
  short/bad part/lost ACK/no retry, upload-only remote artifact warning and final
  veto. One exact InputChatUploadedPhoto/file-only/EditPhoto request after second
  preflight; no automatic reupload/stale handle refresh/helper/fallback. Final
  possible-dispatch failures remain unknown across later matching observations.
* ACK target new identity, full/compact coherence and old-id refusal; rich empty/
  short/missing/duplicate/conflicting/foreign/another-actor/video/removal ACKs;
  genuine new full readback versus reused ACK/cache/request data, malformed/
  partial/permission/owner/deadline loss and preservation drift. Required nulls,
  exact `{}`/null and permanent nonretry receipts across both transports.

Limit the first new UI inspection to six captures: RU desktop selected-image
form/replacement review, EN desktop set review, RU375 replacement review, EN375
form/set review. Use distinctive synthetic square images and long literal labels;
verify full image edges (no hidden crop), explicit action, focus/hit areas,
pending/upload-only/refusal/unknown notices, no payload/path leakage and draft/
receipt retention. Inspect changed failures only after those first captures.

This research pass performs no local runtime, tests, builds, dependencies,
application imports, real-account/session/data actions, legacy access, display,
power/VPN changes or public push. Its only repository change is this ADR.
