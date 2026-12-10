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

Each original Telegram and MAX account slot becomes its own disabled archive.
For example, the legacy IDs `telegram` and `telegram2` become
`legacy-archive-telegram` and `legacy-archive-telegram2`.
People, categories and person-to-platform links survive. Chat and message IDs
remain scoped to the original slot. Basic chat settings, forum topics, message
text and captions, reply links and previous text versions are copied. The archive
preserves valid UTF-16 formatting spans and path-free attachment metadata.
Deleted messages retain a flag. Their deletion times are unavailable in the
old schema.

Folders retain their order, rules and scoped membership. Local folders can
reference chats from more than one archive account. Drafts remain separate per
chat and topic. When old plain chat draft text differs from the formatted copy,
the plain text wins, as in the old app. Local presence sightings are archived
where their account, user ID, kind and timestamp are recognized.

The report counts unsupported rows as skipped. Missing optional columns omit
their metadata. A missing required mapping, duplicate target identity or
malformed known folder rule stops publication. The command keeps session files,
saved credentials, media and avatar files, reaction data, raw payloads, live
outbox work and settings stored outside the database out of the snapshot.

Use the snapshot for offline inspection, or restore it with `ch restore-db`
into a new data directory. That command preserves disabled accounts. To check
the current account, use the app's normal Telegram or MAX sign-in in a separate
account and verify the remote identity before any cache rebind. The archive
identifiers identify local slots and carry no proof of the signed-in user.
