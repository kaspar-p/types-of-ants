# ant-backing-it-up

Takes hourly backups of databases and stores them in `ant-archive`.

## Backups

A loop in `main.rs` calls `POST /backup` once per hour for each configured
project (only `ant-data-farm` today). Each backup:

1. Asks the database's hand for a dump, `GET /dump`, over mutual TLS as its
   identity, and streams it to a local file in the persistence directory. The hand is found in Consul, at the database's `hand_port`. A
   dump that doesn't arrive whole fails the backup and leaves no file. See
   `projects/ant-base-db`.
2. Compresses it with zstd, a piece at a time, and deletes the SQL.
3. Deletes the project's older local backups. The newest stays on the host, in
   case ant-archive has none of it: one, however many uploads fail.
4. Uploads it to ant-archive, in the `b-typesofants` bucket under
   `ant-backing-it-up/backups/{project}/`, as `pgdumpbackup.{time}.bak.sql.zst`.
   ant-archive takes objects up to 2 GiB (`MAX_OBJECT_BYTES`), and
   `ant-backing-it-up.backup.near_size_limit` warns at 80% of it.
5. Rotates that project's backups.

`{time}` is UTC, `2026-09-05.08-07-06`, so listed by name backups are in the
order they were taken. Backups named before 2026-12-26 aren't padded, like
`2026-9-5.8-7-6`; nothing reads a backup's time from its name, so they're read
the same.

Backups taken before compression end in `.bak.sql.zip` but were never zipped:
they're plain SQL, and only the name says otherwise.

## Restoring

`cargo run --bin fetch-backup -- ant-data-farm --source ant-archive` writes the
project's newest backup's SQL under `restore/{env}/`, decompressing a `.zst`
and copying a `.zip` as it is. It finds ant-archive through the Consul agent at
`build.cfg`'s `ANT_MATCHMAKER_HTTP_PORT` on the machine it runs on: on the
laptop, dev's own. `ah tool ant-archive fetch-db-backup` reads prod's from the
laptop.

## Rotation

Rotation keeps the newest backup in each of the most recent periods that have
a backup, and deletes the rest:

| Period | Kept |
| --- | --- |
| hour | 3 |
| day | 7 |
| week | 4 |
| calendar month | 3 |

That's at most 14 backups at once with hourly backups, the periods overlap. Each
is stored 3 times across 4 storage nodes, so with ant-data-farm's ~1 GB dump
before compression that was about 10 GB per node of their 15 GiB. The newest backup is always kept.
Periods are fixed windows of UTC time, so a backup that rotation deletes is
never one a later run would have kept, and if backups stop being taken, no
backups are rotated away.

`POST /clean` with `{"sourceProject": "ant-data-farm"}` runs rotation on its
own.

Deleting a backup only marks it deleted in ant-archive. The space comes back
when the ant-archive vacuum purges it.

## Retired: ant-fs

Backups used to be zipped, encrypted, sent to an `ant-fs` instance, and
recorded in the `ant-backing-it-up-db` database. That path is retired and the
database is removed, with the paths and nonces those backups need, so
`fetch-backup` restores only from ant-archive.
