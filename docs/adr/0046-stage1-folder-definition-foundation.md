# ADR 0046: Stage1 folder definition foundation

Accepted by primary protocol/source review, 2026-11-30. Base isolated App65/native66
candidate85178d3; its full gate is still required. This ADR authorizes exactly the
protocol/SDK and Core/DB foundation below. No App folder operations, native folder
handler, dynamic state observations, mutation, UI or method-count increase is
accepted here; those need concrete paired contracts. The full delivery goal stays active.

## API1.3 additive folder representation

Keep every existing folders method/event wrapper and signature. Add only to Folder:

- kind: custom | default | chatlist, omitted defaults custom.
- matching: generic | telegram, omitted defaults generic.
- is_shared: boolean | null, omitted defaults false, explicit null means unknown.

The same exact omitted/default/null distinction applies in Rust, Python, JSON and
storage. Existing generic true/false/omitted behavior and wholesale Folder/Rules
semantics remain unchanged. Do not turn null into false, or unknown enum values
into custom/generic. Unknown representation is not permission to mutate.
Add the folders.matching capability and bump the declared protocol/SDK API minor
from1.2 to1.3, preserving major1 compatibility. No new negotiation channel or ext
field. Future Telegram folder handlers must advertise/enforce folders together
with folders.matching only for the actual InitializeParams.api_version major1,
minor>=3; older/invalid core receives neither and direct calls must refuse before IO.
This foundation does not enable those native handlers itself.

## Exact Python wire exception, not a global null-policy change

Current wire deliberately strips None and treats null as absent. The sole new
exception is the declared Folder.is_shared property. Annotate that schema property
with generator-only x-wire-preserve-null; this is never a JSON payload field.
The maintained generator emits bool|None with field(default=False,
metadata={"wire_null":True}) for exactly this field. Other nullable defaults,
booleans, merge DTOs and ext dictionaries keep their current behavior.

from_wire uses default false when the property is absent; explicitly present null
is retained as None for this annotated field only. Non-null input still passes the
strict existing boolean decoder. to_wire retains annotated None as JSON null.
An internal dictionary subtype may retain the exact preserved-null field set so
repeated to_wire calls on typed/already encoded folder DTOs do not erase intent.
Nested lists/wrappers must preserve that internal distinction. json.dumps emits
ordinary JSON with no marker, sentinel, type tag or ext property on the wire.

The SDK must narrowly normalize raw Folder values at known schema positions
BEFORE the first lossy encode: FoldersListResult.folders,
FoldersCreateResult.folder, and FoldersSyncedEvent.folders, including typed wrappers
containing raw dictionaries and queued startup notifications. Do not infer Folder
from an arbitrary key name or decode every method result globally. Unknown outer
result fields retain the existing policy. A plain untyped dictionary explicitly
pre-encoded by generic to_wire has already lost null intent; it cannot be recovered.
Document that limit and support typed DTO/from_wire-known-type pre-encoding.

Rust DTOs are maintained directly. Folder.is_shared becomes Option<bool> with serde
default Some(false), no skip_serializing_if, and explicit Default Some(false).
Missing, null, true and false must stay distinguishable through actual wrappers.

## Additive storage without membership loss

Append the next migration (currently latest12). Add typed kind/matching columns
with old-row defaults custom/generic and share_known integer default1 constrained
to0/1. Keep the existing is_shared backing column. FolderRow.is_shared is logically
Option<bool>, default Some(false): share_known0 decodes None; known1 decodes the
exact backing bool. Write both atomically; backingfalse for an unknown is never
exposed as a knownfalse. Malformed known flags fail rather than being coerced.
Preserve existing codec indices where practical, IDs, rowids, unique constraints
and ALL folder_chat sources. No table rebuild/drop/delete or new cleanup authority.
Old true/false rows remain known; existing schema-version checks refuse downgrade.

Carry kind/matching/nullable share state through ingest and wholesale snapshots.
The existing folder_chats source=folder query and set_folder_chats behavior are
already correct; do not redo them or reinterpret folder_members' generic union.
Omitted chat_ids still clears only source=folder, preserving chat/local evidence.
No new dynamic predicate, normal chat flags or count/receipt/source writer changes.

## Fixed future Stage1 semantics (for the later paired contract)

Native DialogFilterDefault0 is an Inbox routing sentinel, not a custom empty-rule
predicate and not root+archived history together. An actual observed Default may
keep native position and a localized empty native title; absent Default has only a
UI-local Inbox fallback, never a fabricated remote Folder0. Archive stays separate.
For Telegram custom/chatlist, explicit exclusion wins, then explicit include/pin.
Nonexplicit chats stay unknown if include_kinds enables a category; empty category
selection is genuinely explicit-only/empty. Do not infer category/unread/mute from
legacy default counters or union(chat/local) membership. Native chatlist does not
prove joined/read-only rights: unknown is_shared remains null. No folder mutation
rights are advertised or granted by these fields. Generic existing behavior stays.

## Required cloud evidence

Schema/Rust/Python/default generation tests cover omitted/false/true/null, invalid
scalar/unknown enum behavior and exact JSON. Actual SDK NDJSON result/error/ACK,
notification and queued startup/double-encode paths preserve only this semantic
null. Unrelated global strip-null and strict boolean tests remain unchanged.
Migration tests preserve preexisting true/false rows and folder/chat/local source
rows across upgrade, reopen, unknown-to-known updates and downgrade refusal.
Actual Core ingest tests prove whole replacement and rollback/source preservation.
Do all runtime/tests/build/dependency work in Actions; no real database or account.

Primary storage clarification: preserve unknown kind/matching strings as the
existing typed Unknown(String) variants; never default/coerce them or grant matching,
routing or mutation authority. Do not add enum CHECKs that erase forward-compatible
literal observations. Known share-state/backing boolean flags are strictly0/1.

Migration13 uses ordinary ALTER TABLE ADD COLUMN inside the actual transactional
migration/user_version engine; its SQL file is not standalone-idempotent. Keep raw
rerun checks for earlier idempotent migrations and verify13 by engine rerun/reopen,
plus forced partial-ALTER failure rolling back all new columns/version to12. Update
the prior blanket idempotence documentation narrowly. No repair/fixup framework.
