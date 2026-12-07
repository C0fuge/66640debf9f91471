# Database backup on Linux

Choose the existing Contact Hub database and a new filename in a directory you
control. For example, from a directory holding the app's `hub.db`:

```sh
ch backup-db --source ./hub.db --output ./backup.sqlite
```

The command uses the [SQLite Online Backup API](https://www.sqlite.org/backup.html)
to take a consistent snapshot, including committed changes in the WAL. It checks
the standalone file before publishing it with mode `0600`. Existing destinations
and SQLite sidecars are refused. If the source is busy, the command can fail and
be run again when the database is idle.

The snapshot contains the database, including messages, contacts and database
settings. It is an unencrypted file. Store it privately. Media, plugin session
files and OS keyring entries are outside the database and outside this backup.

Restore is a separate operation. Reopening the snapshot as the active database
requires reconciling local paths and retained operations, verifying account
credentials and sessions, and preventing automatic dispatch during recovery.
