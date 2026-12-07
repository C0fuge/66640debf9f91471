# Import a legacy cache on Linux

Choose the old Contact Hub database and a new filename in a directory you control.
The legacy database is read through SQLite, including committed WAL data.

```sh
ch import-legacy --source /path/to/old/hub.db --output ./legacy-review.sqlite
```

The result is a mode-`0600` SQLite file for offline inspection. The command
refuses an existing file or the live name `hub.db`. Its JSON report counts
imported and skipped records by table. The legacy database remains the source
for any records outside this mapping.

One disabled archive account represents each of Telegram and MAX when present.
People, categories and person-to-platform links survive. Chat and message IDs
are still scoped to their original platform. Basic chat settings, forum topics,
message text and captions, reply links and previous text versions are copied.
Deleted messages retain a flag. Their deletion times are unavailable in the old
schema. Media retains a kind label where supplied, with no imported file path.

This import leaves out rich formatting, reactions, folders, drafts, presence,
local media and avatar paths, raw platform payloads, and legacy settings outside
the database. It leaves out session files, saved credentials and live outbox
work. Older legacy database variants missing mapped columns are refused instead
of publishing a partial result. A duplicate target identity also stops import.

Inspect the snapshot before arranging a separate account rebind and installation.
The archive accounts are disabled and their stored IDs are local placeholders.
