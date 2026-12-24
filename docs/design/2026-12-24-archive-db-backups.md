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

`StorageNodes`:

- **Encrypts** each dump with age, to the recipient (public key) of the Keychain
  identity, which is ant-backing-it-up's configuration, not a secret. The host
  can write backups and can't read them. Only the laptop decrypts.
- **Puts** each backup on the 3 nodes the ring (below) picks for its key.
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
request to a node that fails is tried again a few times, with backoff, and then:

- **A put** fails the backup, which counts in ant-backing-it-up's metrics as a
  failed backup (`record_backup`). A backup is on its 3 nodes, or it failed.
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
its key beside it, in a sidecar file, and a listing returns
`{hash, key, size, modified}`, filtered by a `prefix` parameter.

## ant-library: the ring

The ring is `placement.rs` in ant-archive: a `HashRing` of storage nodes,
`place_group` and `find_replacement`. It moves to ant-library as a ring generic
over a node with an id, which places an id on `n` nodes, skipping disqualified
ones. ant-archive-storage-client doesn't depend on ant-library, so the ring
can't name its node type.

ant-archive builds the ring's nodes from Consul and ant-archive-db
(`resolve_storage_node_clients`). Its `archive_storage_node` table maps each
Consul node to the `storage_node_id` the ring hashes, its protocol, which Consul
doesn't have, and whether it's active. ant-backing-it-up builds them from
Consul's catalog alone:

- **The ring hashes the Consul node's name**, like `antworker003` or `alex01`.
  Its placements aren't ant-archive's, and don't need to be: `.sys-bootstrap` is
  a namespace of its own.
- **The protocol is a `scheme` key in the service's `Meta`**, as the
  external-services files already carry `metrics_scheme`. Every storage node
  registers it.
- **Every node in the catalog is in the ring.** Health checks aren't read: see
  [A node that fails fails the backup](#a-node-that-fails-fails-the-backup).

## ant-archive-db: rows are deleted

Every row is soft-deleted (`deleted_at = now()`) and none is ever removed, so
ant-archive-db grows with every chunk ever stored: about 213 chunks per
ant-data-farm backup, each with 3 shards and 3 placements, hourly. It was 18.6
MB on 2026-12-03 and 115.8 MB on 2026-12-24, nearly all of it `archive_shard`,
`archive_placement` and `archive_chunk`.

vacuum deletes a placement's row once its node confirms the blob is gone, and a
shard's and a chunk's once nothing points to them. ant-archive-db then holds
what's stored, and so does its backup.

## Restoring

From the laptop, with ant-archive's vacuum stopped: a restored ant-archive-db is
up to an hour old, and every blob put since then has no placement in it.
vacuum's grace is 1 hour (`main.rs`), so its next run would delete them.

1. List `.sys-bootstrap` on the storage nodes for
   `ant-backing-it-up/backups/ant-archive-db/`, and `GET` the newest.
2. Decrypt it with the Keychain identity.
3. Restore it into ant-archive-db.
4. Start vacuum once the blobs put after the backup are accounted for.

## Tests

Integration tests, named after `put_blob_returns_401_wrong_credentials`:

- `put_blob_returns_201_sys_bootstrap`
- `put_blob_returns_401_namespace_not_granted`
- `put_blob_returns_400_main_key_starts_with_sys`
- `get_blob_returns_401_other_users_namespace`, both ways: `main`'s user asks
  `.sys-bootstrap`, and `.sys-bootstrap`'s user asks `main`
- `list_blobs_returns_200_main_excludes_sys_namespaces`
- `list_blobs_returns_200_sys_namespace_excludes_main`
- `list_blobs_returns_200_sys_namespace_excludes_other_sys_namespaces`
- `list_blobs_returns_401_namespace_not_granted`
- `list_blobs_returns_200_keys_by_prefix`
