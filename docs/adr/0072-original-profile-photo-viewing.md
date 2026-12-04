# ADR0072: explicit original-account profile photo viewing

Accepted 2026-12-03 after focused root contract review; implementation remains
unverified until the required independent boundary review and combined cloud gate.
Baseline `75c6455d9b6e6885378e6976a1623f037fa25121`, after the verified ADR0071
checkpoint, Verify47190285632: App126/nativeTelegram101/127, API1.11/schema16.
This document changes no inventory, readiness, schema or runtime. The owner's
continuous rebuild instruction supersedes the older application-work pause.
It authorizes no real-account access, push, CI launch, local application/SDK
execution, dependency work, session migration or power/VPN/display changes.

## Decision and bounded user result

Add one explicit **View profile photo** action in an already observed own-profile,
ordinary sender-profile or ordinary contact-lookup card. Request at most **one**
server-listed photo and show one supported static size in that same card, with
Close photo/Escape and an honest unsupported/unavailable notice. The account and
observed person's literal label remain visible. This is a static photo returned
by that request; do not call it the current avatar, the complete photo history,
the original-resolution image or proof that other/hidden photos do not exist.

No carousel, gallery, total, ordinal, Show more, pagination or cursor is added.
No photo mutation, delete/save/reorder/download/export action, avatar-ready event,
profile/contact/cache-DTO write, automatic avatar fetch, background probe, refresh
loop or group/channel/anonymous-sender fallback is added. Explicit viewing does
necessarily fetch bounded bytes into the private account cache; it grants no
general download or filesystem capability. MAX remains unsupported.

## Frozen contract and why no amendment is necessary

Keep the existing method and its Path meaning exactly:

```text
profile.photos({account_id,user_id,limit?:Limit|null}) -> {paths:[Path]}
core_to_plugin; capability profile.photos; timeout_seconds=60; progress=false
```

`schemas/methods/contacts.json:128–143`, protocol `methods.rs:485–495` and
`registry.rs:1027–1033` already specify actual paths, not remote photo IDs,
receipts, URLs, image descriptors or a paginated list. Native returns zero or
one **actual published account-cache file path**. App keeps it private and
converts it into an existing guarded CachedMediaDescriptor only after real IO.
Do not substitute tokens or encoded IDs in `paths`, fabricate a MessageRow or
write MediaReady to make a viewer accept it.

App always sends exactly `{account_id,user_id,limit:1}`. This Native subset also
accepts omitted/null limit with default1; another valid positive limit is an
explicit NotSupported refusal, never silent truncation to1 or an unlimited
request. Invalid/bool/zero/nonintegral limit is InvalidParams. Native admission
requires duplicate-free raw JSON, canonical positive signed64 decimal user_id,
the original account_id and only these three defined fields. Other syntactically
valid open-contract extensions are unsupported in this subset. Do not globally
close or change the frozen open schema, defaulting rules or generic SDK decoder.

Advertise literal `profile.photos:true` only with the implemented registered
handler, pinned receive/transport checks and original initialize/manifest/API
handshake. Capability is method availability, not person/byte/row authority.
Existing profile/contacts read support alone cannot enable this action. No API
minor, SDK result type, database migration, method or capability-parameter
amendment is needed for this slice. Rich history/count/continuation semantics
would require another accepted contract; this proposal supplies none.

An empty successful native vector means **no photo was returned for this bounded
request**, and the UI uses exactly that meaning. Unsupported/hidden/partial/
malformed/failed observations do not become an empty successful vector. Even a
coherent zero server result does not prove that no private/fallback/personal photo
exists. A nonempty vector makes no total/completeness claim.

## Primary evidence and exact selected wire path

The pinned Telethon1.46.0/layer233 schema establishes:

```text
photos.getUserPhotos#91cd32a8 user_id:InputUser offset:int max_id:long limit:int = photos.Photos;
photos.photos#8dca6aa5 photos:Vector<Photo> users:Vector<User> = photos.Photos;
photos.photosSlice#15051f54 count:int photos:Vector<Photo> users:Vector<User> = photos.Photos;
photo#fb197a65 flags:# has_stickers:flags.0?true id:long access_hash:long
  file_reference:bytes date:int sizes:Vector<PhotoSize>
  video_sizes:flags.1?Vector<VideoSize> dc_id:int = Photo;
inputPhotoFileLocation#40181ffe id:long access_hash:long file_reference:bytes thumb_size:string = InputFileLocation;
upload.getFile#be5335be flags:# precise:flags.0?true cdn_supported:flags.1?true
  location:InputFileLocation offset:long limit:int = upload.File;
upload.file#96a18d5 type:storage.FileType mtime:int bytes:bytes = upload.File;
```

The official [photo-list method](https://core.telegram.org/method/photos.getUserPhotos)
defines a user-targeted list with offset/max_id/limit; those last two positions
do not exist on Contact Hub's frozen method. Send one raw request with
`offset=0,max_id=0,limit=1`, not Telethon's iterator or an inferred continuation.
The [slice constructor](https://core.telegram.org/constructor/photos.photosSlice)
has a separate count, which `paths` cannot preserve. Do not project or infer it.

The official [file method](https://core.telegram.org/method/upload.getFile) permits
part reads and distinct CDN redirects. The pinned `client/downloads.py:23–109`
uses512KiB maximum chunks and a short chunk as EOF; it can borrow exported
senders, migrate, refresh and retry. Those helpers therefore do **not** preserve
the selected original-sender contract. `client/chats.py:301–365` also switches
non-users to message-search semantics. Do not use get_profile_photos,
download_profile_photo, download_media, download_file or generic client(request)
here; existing `downloads.avatar` additionally emits avatar_ready and lacks this
purpose's ownership bounds.

Private exact provenance is `CH-notes/profile-photos-batch-20261203/`:
`source-provenance.json` names every original/saved file, SHA256 and excerpt
line range; `primary/` retains schema and relevant generated request/constructor
and client sources. These derive from the previously publisher-verified1.46.0
wheel/tag audit, without importing Telethon. Pinned api.tl SHA256 is
`c2bbefcaec3285ba46c8af8f429c7012fe5aea253fd16d4be089f91c7c3fa71e`.
The primary upstream [tag schema](https://codeberg.org/Lonami/Telethon/src/tag/v1.46.0/telethon_generator/data/api.tl)
and [download source](https://codeberg.org/Lonami/Telethon/src/tag/v1.46.0/telethon/client/downloads.py)
are the source references. Live official pages inspected for this proposal report
layer225; pinned233 generated/schema source remains wire authority. No upstream
code, application or SDK was imported/executed to produce this evidence.

## Original observation and exact App seam

Add one REQUIRED nullable `photoContext` to existing ProfileView and
LookupView, atomically in App, strict TypeScript validators and fixtures.
It is a new purpose-specific read proof; userContext/contactContext/botContext,
the profile DTO, arbitrary account/user pairs and username spelling cannot
substitute. Existing unrelated contexts retain their meanings and nullability.

Mint only in the same original successful projection that supplies the visible
profile/contact, with known matching authenticated Host self and exact
profile.photos support. Missing self/support, unsafe/non-user target, failed
validation or capacity yields null, without extra RPCs or a success-shaped proof.
Require canonical positive signed64 IDs. Own-profile user_id must equal the
captured Host self. Sender user_id must equal the original confirmed stored
MessageRow.sender_id, after the existing SenderTarget/Identity checks. Contact
lookup uses the exact returned ordinary human Contact.id and original lookup
observation, with explicit nonbot/nondeleted facts; the action performs no new
username/phone lookup. Native independently rejects support/service/bot/deleted/
minimal users even if a sparse Contact lacks those classification fields.

Proofs retain metadata only: original AccountStorageObservation and actual row/
birth/plugin/enabled/storage binding identity, Host producer/connection/run,
handshake/method/capability identity, known self, exact target user, source and
revocation scope. Sender source additionally retains whole parent/topic and
confirmed message incarnation/direction/sent-time/sender fingerprint, using
`profile_cards::SenderTarget` and `contacts_controls::Identity`. No DB lease,
FD, account lock, network task, mutable TL object or path survives human waiting.
Use a bounded purpose registry of128 entries, fixed5min from original projection,
random128-bit opaque tokens, no live eviction. Expiry prevents new opens; it does
not refresh through reads or revoke already installed byte sessions by itself.

Add exactly one App JSON operation on socket and Tauri:

```text
openProfilePhoto({accountId,photoContext})
  -> {accountId,userId,descriptor:CachedMediaDescriptor|null}
```

All three outer result fields and both request fields are required; extras are
rejected. userId comes only from the retained proof. descriptor is null only on
a genuine successful zero-path result; otherwise it is the unchanged four-field
image descriptor `{sessionId,kind:"image",mime,byteLength}`. MIME is an existing
approved image literal and byteLength a canonical positive decimal<=2097152.
Reuse closeCachedMedia and nativeImageSource; no second image transport or new
binary IPC surface. No path, URL, native read ID, access hash, photo ID, filename,
reference, raw ext, dimensions or debug data crosses to the renderer.

Capture the proof synchronously before awaits. Admission uses the existing FOUR
actual App metadata jobs, no waiting queue or parallel unbounded service. The
original deadline is admission+60s before DB/Host/file work. Require the exact
original account/run/self/support/source through every await and final adoption;
no by-ID recapture after replacement, A–B–A change or expiry. Use short genuine
storage bindings for DB snapshots, drop them before network, and reacquire only
from the original observation. Shared sender clear/delete/topic retirement
generations must invalidate source authority; the viewer's per-read source check
must also recheck the original sender row under its existing bound snapshot.

## Native original account, one photo and actual bounded bytes

Use a distinct profile-photo owner/guard, never clear/create/join authority.
Mechanically extend `raw_transport.owner` to select this purpose's holder.
Capture the actual SDK Account/params/data, RequestContext/raw ID/connection,
registered handler/handshake/capability/manifest, sync_lock, client, sender,
connection/transport tasks, known authenticated self key and work interval.
Check those same identities and canceled/reconnecting/disconnected states before
and after every wait and raw send. Require current pinned sender/readers and
request_retries=0,connection_retries=0,auto_reconnect=false,flood_sleep_threshold=0.
Do not relax other features' receive pins or assume client.get_me(input_peer)
proves fresh self.

Native fixes admission+60s before validation/lock waits, with one nonwaiting
profile-photo lane per account and at most FOUR actual photo jobs/plugin. These
are bounded work, not four tasks plus an unbounded queue; reserve before awaits.
Account sync_lock serializes supporting observations with existing native account
work. Preserve that lock and capacity until actual completion. No progress event
is emitted for this progress=false method or renews any deadline.

Within that same owner and deadline:

1. Raw users.GetUsers([InputUserSelf()]) must yield exactly one complete,
   nonmin/nondeleted human self with is_self=true and the exact original
   authenticated self ID/access hash. Known self loss is refusal, not recapture.
2. Self target uses InputUserSelf. Another target may resolve only the original
   session's numeric PeerUser(user_id) locally, with no network resolver, username,
   phone, global entity-cache alias or get_entity fallback. Check exact
   InputPeerUser class/ID and nonzero signed64 access hash, then raw
   users.GetUsers([InputUser(id,hash)]). Require exactly one matching complete
   ordinary nonbot/nonsupport/nondeleted/nonmin User, never UserEmpty, Channel,
   anonymous sender, self mismatch or service identity. Missing original input
   peer is unsupported; do not scan dialogs/contacts to discover it.
3. Raw photos.GetUserPhotos(target,0,0,1). Require exact Photos or PhotosSlice,
   whole-envelope lossless receive validation, photos length<=1 and users<=256.
   Validate all auxiliary constructors/IDs and duplicate identities, not merely
   a convenient matching row. Slice count is strict nonnegative signed32 and
   >=returned length. Slice count>0 with no photo is incomplete/unavailable.
   Empty is accepted only from Photos([]) or PhotosSlice(count=0,photos=[]).
   Nonempty must be one full Photo; PhotoEmpty, malformed/unknown/contradictory
   constructors and unsupported video_sizes never mean empty. Do not replace
   this first entry with a later compatible photo.
4. Validate detached Photo identity/access hash/DC/date/file reference and all
   sizes before selecting: nonzero signed64 photo ID/hash, positive signed32 DC,
   signed32 date and nonempty file reference<=8192 bytes. Bound sizes<=64; duplicate type
   keys/unknown constructors or invalid integers refuse. This slice chooses the
   largest-area supported ordinary PhotoSize whose known positive byte count
   <=2MiB and positive dimensions have product<=32,000,000; deterministic ties
   use width,height,type. Allow only the existing static type letters
   `smxywabcd`. Recognized other size constructors are unavailable choices, not
   placeholders, generated JPEGs or permission to fetch another photo. With no
   usable size return NotSupported, never paths:[]. Video photos are excluded.
5. To preserve the real original sender without introducing exported-sender/
   auth/export lifetimes, require photo.dc_id equal the captured original
   session/sender DC. Cross-DC files, FileMigrate, CDN redirects, reference expiry,
   reconnect and flood errors are explicit unsupported/unavailable failures;
   no borrowed sender, help.GetConfig, session repair, file-reference refresh,
   retry or alternate-size/photo fallback. This intentionally finite subset
   may refuse otherwise valid Telegram photos.
6. Raw upload.GetFile with original InputPhotoFileLocation and chosen type,
   precise=true,cdn_supported=false,512KiB limit, offsets0,512KiB,… . Accept only
   genuine upload.File and supported static storage type. Each byte vector is
   <=512KiB; accumulate<=2MiB in an owned bounded sink before filesystem work.
   Require exact declared PhotoSize.size and genuine EOF: the final short chunk
   must exactly complete it; an aligned final full chunk requires one following
   empty reply. At most FIVE file requests, including that EOF probe. Premature
   EOF, any excess, empty initial data, unknown type, malformed result or budget
   exhaustion fails without publication; never truncate into a success image.
7. Fresh raw self again, identical original facts, then publish only complete
   supported static bytes using existing cache.atomic_file and the actual
   shielded executor/publication/FD-inode checks from sticker_thumbs._publish.
   Its preliminary static recognition is not codec validation; App performs
   the full static-container check below. Capture and drain the actual executor
   future through repeated cancellations. Recheck original control/deadline
   around write, fsync, publish, fd verification and final serialization.
   Return only the exact published path. No avatar_ready/media_ready event or
   identity/profile metadata write occurs. A published private file may remain
   after late refusal; do not claim rollback, delete it or grant cleanup credit.

Each raw receive retains the existing1MiB envelope ceiling, exact request-local
receiver/response identity, lossless flag/byte roundtrip and complete consumption
checks in raw_transport.raw. Pin only the added requests/constructors from the
saved layer233 source, including upload.File/CDN redirect and size variants.
Strict field/shape checks accompany pins; hashes alone do not prove received
identity. At most four supporting metadata RPCs (self,target,list,self) and five
file RPCs occur; self-target omits the separate target read. No recursive parser,
network scan or collection truncation is an escape from these bounds.

## Host support-read settlement and genuine viewer ownership

Current `HostHandle::call_raw`/pinned.call_read cannot by themselves retain a
consumer's actual work guard through malformed late frames/process drains.
Add a narrow sealed profile-photo read origin/record, patterned on the actual
supporting-read records in host/creation.rs and host/clear_history.rs, with no
mutation ACK, receipt, source-upload permit or canonical write. Its original
producer/storage/run/self/connection/negotiation identity, raw published request
ID, fixed deadline, cancellation and **same actual App job guard** remain joined.
Host fixes its own original60s before queue/write/flush; limits only shorten.

Scan raw candidate IDs/collisions before serde filtering, including duplicate/
alias IDs and already retained old IDs; integrate older-family scans. A result
settles only on a genuine original correlated duplicate-free JSON-RPC2.0 frame
with one result and exactly `{paths:[...]}`, zero/one nonblank path<=8192 bytes,
result<=16KiB and frame<=20KiB. Broad generic schemas remain open elsewhere.
Errors use the existing strict supporting-read grammar: exactly structured
code/message/data, known data.code and matching numeric pair, error<=4096 bytes
and frame<=8192 bytes;
absent/null data or unknown-code fallback cannot settle this record. No new
refusal/error taxonomy is proposed. Native must drain its actual raw/network/
executor job **before every final result or error**, including cancellation;
do not copy sticker_thumbs.invoke's early outer cancellation return.

Caller loss, timeout, malformed/duplicate response, canceled sender future,
bare EOF or local connection error revoke adoption but do not release the same
pending/native transport/support-read/App work. Retain them until genuine late
original response settlement or observed owned process exit and actual writer/
reader/callback/task drain. raw_transport.TransportTasks/lost_completion rules
remain; lost completion can require process exit. Stop/restart/auth/reconnect/
shutdown revoke Native publication, disconnect and drain actual tasks; a lost
drain waiter does not abort that owned drain. Late success cannot renew a context,
reopen UI, adopt another account or start a retry. A read failure is a sanitized
read error, not a fictional remote mutation outcomeUnknown receipt.

Treat the path as untrusted even after valid correlation. Recheck original App
target/source, acquire genuine AccountStorageBinding and use configured
HostConfig.cache_dir(original account) only. Extend cached_media::Target with a
distinct ProfilePhoto purpose, analogous to StickerThumbnail, and an independently
retained check for original owner/run/self/support/source. Do not relabel it as
a sticker, History item, ManagedStage upload source or Media record.

Use existing CacheRead/CacheFile/StageReadScope/DirectoryLifetime: anchored parent
descriptors, no symlinks, strict root containment, regular same-UID single-link
file, original mode/inode/device/size/mtime/ctime fingerprint, exact-length
64KiB-checkpoint reads and before/after pathname/FD checks. Open only the actual
original returned path; no pathname rewriting/reopen or arbitrary cache scan.
Directory accounting grants neither messenger authenticity nor cleanup credit.

Reuse cached_media/static_image.rs's actual full JPEG/PNG/WebP container parsing,
2MiB bound and32,000,000 pixel bound, animation/trailing-data/CRC/structure checks;
no SVG/HTML/GIF/APNG/animated WebP, video, remote URL, extension-only trust or
decoder/transcoder dependency. Selected TL dimensions and actual image dimensions
are independently bounded; no promise of codec validity or original resolution.
Browser decode errors remain unsupported. Keep existing TWO viewer sessions and
FOUR actual reader jobs,60s idle/30min hard lifetime, trusted-main ch-media image
route, exact opaque token validation, range/HEAD behavior and CSP/ACL. No limit
increase, second pool, asset/file URL, HTTP listener or image binary IPC widening.

Installation is within the original open deadline and proof expiry. Every byte
read rechecks original binding/owner/run/self/support/source and unchanged FD;
proof expiry alone after installation follows existing viewer lifetime semantics.
Actual file/anchored descriptors close before scope/binding/directory ownership;
in-flight workers retain those same guards after registry removal. Lost open
reply/descriptor adoption closes that exact session; rejected late descriptor is
closed too. Close/revocation prevents future bytes, without claiming erasure of
bytes already delivered to WebView memory. Account removal and App shutdown
wait for actual reader/Host jobs before Core teardown, even if waiters vanish.

## Explicit UI behavior and acceptance boundaries

One button appears only with fresh nonnull photoContext, literal capability,
active observation subscription and native image-source adapter. Existing watch
registration must finish before admission. Reuse the client-wide actual media
open/source lane; no viewer eviction or automatic IO on mount/render/focus/scroll/
locale/hover. Capture immutable card/account/user/source/context/generation.
Disable repeat clicks until real open/source settlement; close the photo on card
refresh/close, account/run/self/support/source change, admitted related user action
or invalidated sender row. No subsequent success resurrects a closed image.

Source attachment/disposal must retain existing StrictMode-safe cleanup and close
exactly the issued token on every late/error branch. Display safe literal labels,
RU/EN copy, loading/unavailable/unsupported/decode error and the bounded empty
notice; leave profile observations, thread/topic, composer/drafts, selection,
reply/caption/files, main cached viewer and outbox untouched. Escape closes the
photo first; focus returns to its button before ordinary card dismissal.

Acceptance scenarios, required later in isolated cloud gates:

- Genuine synthetic own, confirmed ordinary sender and observed contact open:
  original numeric identities, one photos request, bounded raw chunks/EOF,
  actual published file, genuine purpose target, real descriptor/bytes/Close.
  A PhotosSlice count>1 still shows one bounded observation without total/history
  claims. Coherent zero vector alone gets the bounded empty notice.
- Forged/missing/foreign/expired/wrong-purpose context, account/storage equal-ID
  replacement, unknown/changed self, caps/handshake/run change, deleted/changed
  sender row/topic/clear generation, username-cache alias and wrong User/Photo
  cannot dispatch/adopt bytes. Unsupported peer/video/size/DC/redirect/ref expiry
  stays unavailable, with no fallback fetch or empty/full-history invention.
- Reject duplicate raw IDs/fields, wrong/late IDs, malformed paths/result/errors,
  unknown flags/constructors, excess vectors/references, path escape/symlink/
  hardlink/FIFO/device/alias, same-path replacement and in-place mutation. Existing
  Host original read collision and native transport/error boundary regressions
  remain passing; no raw flag/error fallback can release retained work.
- Exercise0-byte, short/excess/aligned2MiB and required empty-EOF probe, fifth
  nonempty chunk, timeout/cancellation at each raw receive and queue/fsync/FD/
  adoption checkpoint. Four actual jobs/two sessions cannot be exceeded by lost
  callers or waits. Hold actual support-read/process/FS work through caller loss,
  malformed late reply, EOF, stop and lost shutdown/drain waiter; release only
  after real settlement. Verify no progress renewal or hidden retry.
- Full-container static format/pixel/byte/animation/truncation cases feed the
  actual App reader, not only fixture URLs. Extend genuine synthetic native
  WebKit image smoke through this purpose target and real descriptor/Close/
  old-token refusal. Keep existing History/sticker/audio/video smoke gates.
- Browser unit/Chromium cases prove explicit-only IO, exact nullable context
  migration, RU/EN desktop/375 layout, pointer/focus/Escape, literal long text,
  honest empty/unsupported/decode states, account/card/source races, no repeated
  admission or resurrection, and unrelated draft/viewer preservation. Inspect
  only the first changed layouts and concrete visual failures.

Root review boundaries: frozen paths/default-limit/empty semantics; original
profile/contact/sender context and source retirement; raw Native user/photo/file
selection and same-DC restriction; Host actual support-read/process settlement;
CacheRead/FD/session adoption and UI disposal. Accept those together before paired
Native+Core/App+UI implementation. Follow with one focused independent source
review and the required combined cloud verification; no readiness/count promotion
from this documentation commit, fixture success or source reasoning alone.
