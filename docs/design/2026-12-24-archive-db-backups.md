# Backing up ant-archive-db

ant-backing-it-up backs up every database to ant-archive, except ant-archive-db.
Its backups go to the storage nodes directly, into a namespace of their own,
`.sys-bootstrap`, so restoring it needs no ant-archive and no ant-archive-db.
Only the place a backup is put changes: its name, its retention and its metrics
are the same as every other database's.

## Why

ant-archive-db holds each object's data encryption key, wrapped by the KEK
(`archive_object.encrypted_dek`, `routes/objects/kek.rs`). Without it, every
blob on the storage nodes is ciphertext that nothing can decrypt, and that
includes every other database's backups. A backup of ant-archive-db stored in
ant-archive can only be read by a running ant-archive, which needs
ant-archive-db.

Nothing else holds a copy:

- ant-archive-db runs only on antworker006 (`services.json`).
- ant-data-silo mirrors it without `encrypted_dek` and `tek_derivation_key`,
  which migration 012 marks `sensitive`.

The KEK is the secret `ant_archive_kek`, in ant-zookeeper's secrets-db,
encrypted to the age identity in the macOS Keychain. It is recovered apart from
the fleet.

## ant-backing-it-up: a second `BackupStore`

Rotation already goes through the `BackupStore` trait (`rotation.rs`):
`list_backups`, `put_backup` and `delete_backup`, implemented by
`AntArchiveClient`. A second implementation, `StorageNodes`, stores backups in
the storage nodes' `.sys-bootstrap` namespace. ant-archive-db's backups use it,
every other source's keep `AntArchiveClient`.

Unchanged: the key
(`ant-backing-it-up/backups/<source>/pgdumpbackup.<time>.bak.sql.zst`), `Slots`
and its retention, `save_backup` and the metrics.

`Destination::of` in `lib.rs` sends ant-archive-db's to `StorageNodes`, and
`Destination::size_limit` is the biggest backup each store takes, ant-archive's
`MAX_OBJECT_BYTES` or a node's `MAX_BLOB_BYTES`, which
`ant_backing_it_up_backup_size_limit_bytes` records per project.

ant-archive-db is dumped like ant-data-farm, through its hand,
`ant-archive-db-hand` in `projects/ant-archive-db/docker-compose.yml`, on ports 3282 (`hand`) and
3283 (`metrics`).

`StorageNodes` (`src/storage_nodes.rs`):

- **Encrypts** each dump with age, to the recipient (public key) of the Keychain
  identity, `ANT_BACKING_IT_UP_AGE_RECIPIENT` in each environment's build.cfg,
  which `ah tool secret print-recipient` prints. It's configuration, not a
  secret. The host can write backups and can't read them. Only the laptop
  decrypts.
- **Wraps** each in a TEK, as a node takes every blob: `sha256` of a fixed
  prefix and the backup's key. The node only checks that what it's sent
  decrypts; the backup is age-encrypted inside, so a TEK anyone can work out
  gives nothing away, and a restore needs nothing stored to find it.
- **Puts** each backup on the `ANT_BACKING_IT_UP_REPLICATION_FACTOR` nodes the
  ring (below) picks for its key, 3 when it's unset. Dev and beta run one
  storage node, so `.anthill/dev.sh` and beta's `build.cfg` set it to 1.
- **Lists** by asking every node for the prefix, and merges the lists by key. A
  backup's `created` is the oldest `modified` of its copies.
- **Deletes** a backup from every node that listed it, not the nodes the ring
  picks now. With no database there's no record of where it was placed, and the
  ring moves when a node joins or leaves.

It authenticates as its own user, `ant-backing-it-up`, with its own client
secret in the format of `ant_archive_storage_client_auths`, one
`host:user:password` line per host: `ant_backing_it_up_storage_client_auths`, a
`host_user_password` secret.

### A node that fails fails the backup

No node is skipped or replaced. hisbaan01 and alex01 run no Consul agent, so
nothing checks their health: they're in the catalog from
`projects/ant-archive-storage/external-services/`, whether they're up or not. A
request to a node that fails is tried 4 times, 4, 8 then 16 seconds apart
(`Retry::BACKUPS`), and then:

- **A put** fails the backup, which counts in ant-backing-it-up's metrics as a
  failed backup (`record_backup`). A backup is on all of its nodes, or it
  failed.
- **A listing** fails the rotation before it deletes anything: slots worked out
  from some of the nodes aren't the ones worked out from all of them.
- **A delete** fails the rotation. The backup is still listed by the nodes that
  kept it, and the next rotation deletes it again.

## ant-archive-storage: namespaces

### The auth secret: `user_hash`

`ant_archive_storage_auth` is a `user_hash` secret (ant-library's
`secret::format::UserHashes`): one `user:base64(sha256(password))[:namespaces]`
line per user. The optional third field lists the namespaces the user may use,
separated by commas. A line without it may use `main`, the namespace there is
today. `authenticate` in `routes/blobs.rs` lets a user in only where it's
granted, so a user granted only `.sys-bootstrap` is refused in `main` today.

```txt
ant-archive-username-b7:q1LwX3m9...=
ant-backing-it-up:Zk9pR2t4...=:.sys-bootstrap
```

A node's file is derived, never written by hand:
`ah tool ant-archive derive-node-auth <node>` hashes each client's login for the
node, for each client `projects/ant-archive-storage/clients.json` lists, with
the namespaces it grants. ant-backing-it-up's line is its entry there:

```json
{
  "client": "ant-backing-it-up",
  "secret": "ant_backing_it_up_storage_client_auths",
  "namespaces": [".sys-bootstrap"]
}
```

A node on code from before `user_hash` reads `Zk9p...=:.sys-bootstrap` as one
hash and refuses the user. The storage nodes are deployed before the line is
added.

### Layout

| Namespace      | Directory              |
| -------------- | ---------------------- |
| `main`         | `{root}/blobs/`        |
| `.sys-[a-z-]+` | `{root}/{name}/blobs/` |

A namespace is a name, never a path: one that matches neither row is refused
before a path is built. A new system namespace is a grant in the secret, with no
code. Blobs keep the same hashed layout (`blob_path`) under their namespace's
directory.

### Requests

| Request                                              | Namespace        |
| ---------------------------------------------------- | ---------------- |
| `PUT`, `GET`, `HEAD`, `DELETE /{key}`                | `main`           |
| `GET /?after=...`                                    | `main`           |
| `PUT`, `GET`, `HEAD`, `DELETE /.sys-bootstrap/{key}` | `.sys-bootstrap` |
| `GET /.sys-bootstrap/?after=...`                     | `.sys-bootstrap` |

ant-archive's requests don't change.

### Namespaces never see each other

Every request, a listing included, reaches one namespace's directory, and no
namespace's directory is inside another's: `main`'s is `{root}/blobs/`, and each
`.sys-*` one's is a sibling of it, `{root}/{name}/blobs/`. A listing walks its
namespace's directory only, as `list_blobs` walks `{root}/blobs` today, so:

- `main`'s listing, which vacuum reads as ant-archive, never returns a blob of a
  `.sys-*` namespace, so vacuum never deletes a backup as an orphan.
- A `.sys-*` namespace's listing never returns a blob of `main` or of another
  `.sys-*` namespace.
- A user lists only a namespace it's granted. Asking for another's is 401, never
  an empty list.

`bytes_on_disk`, which counts the node's stored bytes for its metrics, walks
`{root}/blobs` too, and counts every namespace's directory instead.

`main` refuses a key that starts with `.sys-` with 400, so `/.sys-bootstrap`
without its slash never reads as a key.

### One extractor

`authenticate` returns the user's namespaces in place of `()`. An extractor
reads the request's namespace from its path, authenticates the credential, and
gives the handler its namespace's directory. A wrong password and a user without
the namespace are both `AccessDenied`, 401: a user is refused the same way
whether it's unknown or only not allowed in. Handlers use the directory where
they use `state.root`.

### Listing returns keys

Rotation lists by prefix, but a node keeps only each key's hash. Each blob gets
its key beside it, `{hash}.key`, written before the blob, and a listing returns
`{hash, key, size, modified}`, filtered by a `prefix` parameter. `key` is none
for a blob written before keys were kept, which no prefix matches.

A key with slashes, like a backup's, is one path segment, its slashes escaped
(`%2F`), as ant-archive-storage-client sends it.

`/{namespace}/` is registered before `/{storage_key}`: ant-library's `Routes`
gives a path no trailing-slash redirect when the path with the slash is a route
of its own.

## ant-library: the ring

The ring is `placement.rs` in ant-archive: a `HashRing` of storage nodes,
`place_group` and `find_replacement`. It moves to ant-library as a ring generic
over a node with an id, which places an id on `n` nodes, skipping disqualified
ones. ant-archive-storage-client doesn't depend on ant-library, so the ring
can't name its node type.

ant-archive builds the ring's nodes from Consul and ant-archive-db
(`resolve_storage_node_clients`). Its `archive_storage_node` table maps each
Consul node to the `storage_node_id` the ring hashes, and whether it's active.
ant-backing-it-up builds them from Consul's catalog alone:

- **The ring hashes the Consul node's name**, like `antworker003` or `alex01`.
  Its placements aren't ant-archive's, and don't need to be: `.sys-bootstrap` is
  a namespace of its own.
- **The protocol is a `scheme` key in the service's `Meta`**, as the
  external-services files already carry `metrics_scheme`: `https` for hisbaan01
  and alex01, their own public TLS, and `https` for the fleet's nodes, which
  ant-host-agent registers serving mutual TLS (`service_meta`). Both callers
  reach a node through `ant_library::http::Client::base_of`, which tells the two
  apart by the `typesofants:service` tag only ant-host-agent's registrations
  carry. A node without a `scheme` fails the backup.
- **Every node in the catalog is in the ring**, from
  `ServiceDiscovery::resolve_catalog`. Health checks aren't read: see
  [A node that fails fails the backup](#a-node-that-fails-fails-the-backup).

`ant_library::ring::Ring` places an id on the nodes that follow its hash, each
node at the hash of its `RingNode::ring_id`, as ant-archive's `HashRing` of
`node_id`s did, so no stored chunk moves.

## ant-archive-db: rows are deleted

Every row is soft-deleted (`deleted_at = now()`) and none is ever removed, so
ant-archive-db grows with every chunk ever stored: about 213 chunks per
ant-data-farm backup, each with 3 shards and 3 placements, hourly. It was 18.6
MB on 2026-12-03 and 115.8 MB on 2026-12-24, nearly all of it `archive_shard`,
`archive_placement` and `archive_chunk`.

vacuum deletes a placement's row once its node confirms the blob is gone
(`delete_placement`), then `delete_purged_rows`: the shards, chunks and objects
of objects no key points to and nothing is placed of, past the grace period,
deleted keys no object names, and the placements an older vacuum only marked
deleted. ant-archive-db then holds what's stored, and so does its backup.

Deleting rows can take the newest timestamp with it, which `last_activity`
reads, and a client only ever adds newer ones. vacuum records the lower of the
activity before and after its pass, so a pass whose own deletes lowered it
doesn't make the next one run.

## Restoring

A restored ant-archive-db is up to an hour old. An object put since then has its
data encryption key and TEK derivation key only in the database that was lost,
so its blobs can't be read again; vacuum deletes them as orphans, which loses
nothing. An object deleted since then is in the restored database with blobs
vacuum already deleted: reading it fails, and deleting it again works.

From the laptop:

1. Stop ant-archive: the dump drops and creates the database, which Postgres
   refuses while ant-archive is connected.
2. `ah tool ant-archive fetch-db-backup > ant-archive-db.sql`: the newest
   backup, from the first node that has it, decrypted with the Keychain
   identity, decompressed. `--key` names another.
3. `projects/ant-archive-db/scripts/restore.sh prod ant-archive-db.sql`, with a
   psql at least as new as the pg_dump that wrote the dump, the server's own,
   which the script checks: an older one skips meta-commands it doesn't know,
   like 18.7's `\restrict`. It stops at the first error.
4. Start ant-archive.

## Observability

Besides `ant-backing-it-up.backup.stale` and `near_size_limit`, which compares
each backup to its own store's limit, `ant-backing-it-up.backup.missing` fires
when one of prod's databases, each `job` with a `pg_up` but the exporter's
own, has no backup timestamp for 2 hours: a database never backed up has none for `stale` to age, like ant-archive-db before
its first backup on the nodes.

## Beta

Beta has no storage nodes and no ant-archive-db. Its ant-backing-it-up still
declares `ant_backing_it_up_storage_client_auths`, which ant-zookeeper pushes
like every secret an anthill.json declares, and its ant-archive-db backup fails
each hour at the dump, as its ant-data-farm backup does at ant-archive.

## Tests

- `projects/ant-archive-storage/tests/integration/namespaces.rs`: puts, gets and
  deletes in `.sys-bootstrap`, keys with slashes, 401 for a namespace not
  granted both ways, 400 for a `main` key starting `.sys-` and for names that
  aren't namespaces, each listing excluding every other namespace, listing by
  prefix, and `bytes_stored` counting every namespace at start.
- `projects/ant-backing-it-up/tests/integration/storage_nodes.rs`: real nodes in
  a real Consul's catalog: a backup on 3 of 4 nodes in `.sys-bootstrap`, read
  back only with the identity, listed once, deleted everywhere, and failing for
  a node that's down, has no `scheme` or has no login.
- `projects/ant-library/src/ring.rs`: placements match ant-archive's
  `HashRing`'s.
- `projects/ant-library/tests/integration/sd.rs`: the `scheme` meta, and the
  catalog listing an unhealthy instance.
- `projects/ant-archive/tests/integration/main.rs`: vacuum deletes the rows of
  purged objects and of placements purged before, keeps those in grace, and
  still skips a pass with no new activity.
- `projects/ant-backing-it-up/alerts.test.yaml`: `missing`, and each backup
  against its own store's limit.
