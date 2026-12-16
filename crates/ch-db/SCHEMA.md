# ch-db schema

SQLite, WAL, `foreign_keys=ON`, busy timeout 5 s, `STRICT` tables. Migrations are numbered SQL
files in `migrations/`, applied on open in their own transactions and stamped into
`PRAGMA user_version` (current: 13). Earlier object migrations use `IF NOT EXISTS`;
additive column migration 0013 is rerunnable only through the version-guarded
migration engine, not as standalone SQL. A file newer than the
build is refused (`SchemaTooNew`). `migrations::fixups` runs on every open for idempotent
add-missing-column repairs.

Migration 0005 adds inert managed-upload source/attempt/journal metadata and an
atomically maintained conservative reverse-reference index. Its bounded coverage,
writer matrix and authority limits are documented in [MANAGED_REFERENCES.md](MANAGED_REFERENCES.md).
It enables no registration, source dispatch, path detachment or filesystem cleanup.

`Db::transaction` uses `BEGIN IMMEDIATE` for service writes. It waits for the WAL writer
before reading, so another service cannot commit between a validation read and its update.
Read-only search snapshots use a deferred transaction on the connection.

Conventions: timestamps are `INTEGER` unix **milliseconds** UTC (`Millis`; `ch_protocol::Timestamp`
round-trips losslessly). Booleans are `0/1`; a nullable boolean column is a tri-state where `NULL`
= unknown/not reported. Nested DTOs are stored as JSON text in the wire format (`*_json`). Platform
ids are opaque `TEXT`, compared byte for byte, never parsed.

## Tables

| table | key | what |
| --- | --- | --- |
| `plugin` | `plugin_id` | Manifest facts, `enabled`, `installed` (entry present). |
| `account` | `account_id` | `plugin_id`, settings object, last `status` (state, detail, reconnecting), `me_user_id`, display order. |
| `person` | `id` | A human across platforms (card + categories). Never merges chats. |
| `category` | `id`, `name` unique | Relationship tag: colour, order. |
| `person_category` | `(person_id, category_id)` | Tags on a person. |
| `platform_handle` | `(account_id, user_id)` | One `Contact` on one account plus identity: `person_id`, `link_source` (`auto_phone`/`auto_username`/`manual`/`created`), latest `OnlineStatus`. |
| `settings` | `key` | Core/UI settings as JSON values. |
| `conversation` | `(account_id, chat_id)` | `Conversation` columns + local state: `is_gone` (left/not in last `conversations.synced`), `notify_override`, `notify_sound`, `wallpaper`, `local_read_at`, `last_message_*` preview. |
| `conversation_wallpaper` | `conversation_id` | Local preset, bounded raster image, or reset, with a monotonic revision. |
| `folder` | `(account_id, folder_id)` | Platform folders; `account_id = ''` is a local hub folder. `rules_json` wholesale. |
| `folder_chat` | `(folder_account_id, folder_id, account_id, chat_id, source)` | Membership by platform ids (survives any event order). `source` = `folder` (`Folder.chat_ids`), `chat` (`Conversation.folder_ids`) or `local` (hand-edited); each event replaces only its own source. `folder_account_id = ""` for local folders. Membership = union (`folder_members`). |
| `topic` | `(conversation_id, topic_id)` | `Topic` columns + `is_gone` (after a complete `topics.upsert`), `read_outbox_max_id`. |
| `message` | `(conversation_id, message_id)` | `Message` scalars as columns, nested objects as JSON; derived `media_kind`, `reply_to_id`, `has_link`; tombstone `deleted_at`/`deleted_by`. |
| `message_version` | `id` → `message` | Content (text, entities, media) before an edit replaced it. |
| `message_reaction` | `(message_id, key)` | Current reactions, replaced wholesale; `key` is `e:<emoji>` / `c:<id>` / `paid`. Reactors stay in `message.reactors_json`. |
| `draft` | `(conversation_id, topic_id)` | `topic_id = ''` for the chat; empty text = row deleted. |
| `member` | `(conversation_id, user_id)` | Group members (from `members.list`). |
| `message_fts` | rowid = `message.id` | FTS5 external-content index over `text` (`unicode61 remove_diacritics 2`, prefix 2/3), maintained by triggers. |
| `outbox` | `id`, `client_id` unique | Core-initiated sends/edits: method + params, `state` (`queued`→`sending`→`sent`/`failed`/`cancelled`), attempts, backoff, echo message, result ids, progress. |
| `history_state` | `(conversation_id, topic_id)` | Oldest fetched page cursor, `reached_start`, oldest/newest known message. |
| `history_gap` | `id` | A hole `(after_message_id, before_message_id?)` to close with `history.fill_gap`. |
| `media_file` | `path` | Every cache file the core knows (kind, bytes, owning message, LRU). |
| `presence_log` | `id` | Local log of a contact's online/offline/typing/read/reacted events (a setting enables it). |
| `local_activity_read_frontier` | `conversation_id` | Highest known native read receipt for the exact DM peer. This ordinary receipt metadata persists across opt-out and Clear. |

## Invariants

- One row per `(account_id, chat_id)`, `(conversation_id, message_id)`, `(conversation_id, topic_id)`,
  `(account_id, user_id)`: re-sync is idempotent by key.
- `message.topic_id` is a text reference, not a FK: messages may name topics the core has no row
  for yet (legacy data has 996 such rows).
- Deleting an `account` cascades to handles, conversations, topics, messages, versions, reactions,
  drafts, members, history, outbox and presence log; folders and `media_file` rows are removed
  explicitly by `delete_account`. Persons and categories survive account removal.
- Deleting a `person` sets its handles' `person_id` to `NULL` (they become "unlinked").
- `message.deleted_at` set = tombstone (kept-deleted). Tombstones stay in FTS and are filtered out
  by `deleted_at IS NULL` unless the caller asks for them.
- Local outbox echoes are message rows with `message_id = 'local:<client_id>'` and
  `delivery = 'sending'`; a successful send re-keys the row to the platform id.
- On-create defaults (`archived`, `unread_*`, `is_self_chat`, `edited`, `is_scheduled`, topic
  flags) are `NOT NULL DEFAULT` columns; every other DTO field is nullable (absent = unknown).
- `folder.account_id = ''` (not `NULL`) so the unique index covers local folders.

## Legacy import (later)

The old app's `person`, `category`, `platform_handle`, `conversation` (incl. `is_gone`,
`notify_*`, `wallpaper`, per-topic `draft_json`), `message` (incl. `is_deleted` → tombstone),
`message_version`, `presence_log` and `.env`/QSettings settings all have a direct home above.
Media and avatar paths go to `media_file` + the row's path columns after copying.


## Schema 10: managed_sent_receipt

Immutable version1 logical native file-delivery history, indexed by client ID and
original owner generation. Captures original Source/publication/dispatch/producer
identities, canonical params, result IDs/digest and a bounded Sent status snapshot.
Insertion requires exact existing native settlement and canonical Sent lineage.
Updates and deletion while its account exists refuse; account deletion cascades
metadata only. Original client/stage/path and item IDs cannot be reused. There is
no Source/outbox FK: a future separately verified collector may detach active
records while preserving exact logical idempotency. History has no total256-row
budget and never supplies readers, dispatch, filesystem closure/absence or quota
permission. Actual files, active records and all charges remain retained today.


## Schema 11: negative Source retirement metadata

managed_source_retirement records exact immutable original Source/birth/promised
positive native dispatch/producer/owner/Sent lineage, bounded evidence and
one-step progress labels. managed_source_retained is immutable exact negative
handoff preserving the same Source and its charge; account deletion cascades only
metadata. Pending/retained deletion/reuse and reference-write fences keep unsafe
work blocked. Neither table supplies IO, native reader closure, absence, resumed
cleanup or allocation permission. Original runtime/startup readers and actual
consuming Source close integration remain separately required before activation.

## Schema 12: reference deletions advance the snapshot clock

The idempotent managed_ref_row DELETE trigger advances managed_ref_clock for
actual consumer deletion/cascades, in the same transaction and rollback. Earlier
migrations and reference formats are unchanged. Revision comparisons can now
notice removed vetoes promptly; the clock still grants no IO, FD/native closure,
cleanup, replay or resource-release permission.


## Schema 13: folder definition observations

Migration 0013 adds `kind` (old rows: `custom`), `matching` (old rows: `generic`)
and constrained integer `share_known` (old rows: 1) to the existing `folder` table.
No table is rebuilt or dropped. Existing rowids, `(account_id,folder_id)` uniqueness,
backing `is_shared` values and every `folder_chat` source remain unchanged.

`FolderRow` carries typed `FolderKind`/`FolderMatching`; unknown string literals
round-trip as `Unknown(String)`, granting no routing, matcher or mutation authority.
Sharing is `Option<bool>` with a default of `Some(false)`. `share_known=0` decodes
unknown (`None`); known 1 decodes the exact original backing 0/1. Writes set both
columns in one statement, storing backing 0 for unknown without exposing it as a
known false. Malformed flags refuse decoding rather than coercing nonzero to true.

Folder ingest remains a whole definition snapshot. New fields are copied exactly;
omission retains the protocol defaults rather than prior snapshot values. Existing
`folder_chats` reads only source `folder`; `folder_members` keeps its generic union.
No dynamic Telegram predicate, inferred chat counter/state, cleanup or new membership
writer is implemented by this foundation. Upgrade/version advancement is one real
SQLite transaction; failed ALTER or ingest leaves the earlier data/version intact.

## Schema 16: acknowledged ordinary history boundary

`conversation_clear_state` owns one nonreusable AUTOINCREMENT incarnation per
conversation row, a monotone signed32 canonical ID watermark, and its local
History generation. Conversation deletion cascades this state; an equal
replacement receives a fresh incarnation and no watermark. A sealed original
Host ACK is required by Core before calling the transaction-only storage helper.
The helper hard-deletes covered ordinary rows through existing cascade/FTS and
managed reference clocks, and clears all prior History cursors and gaps in the
same transaction. Core derives its preview from survivors before committing.
Scheduled/local records, retained send evidence, media files and downloaded bytes
remain. Shared ingress suppresses covered observations before derived writes;
SQL triggers also reject direct ordinary inserts/rekeys behind the watermark.
Old History work compares its captured generation inside its actual writer.
