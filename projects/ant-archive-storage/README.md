# ant-archive-storage

The storage node service for `ant-archive`, stores bytes received.

## Protocol

It is WebDAV compatible for all point operations (`GET`, `PUT`, `HEAD`, `DELETE`
on `/{storage_key}`), but supports only a flat namespace, no subdirectories.

Because only the hash of each key is stored (see
[Storage format](#storage-format)), two more endpoints work with hashes:

- `GET /?after={hash}&limit={n}&prefix={prefix}` lists blobs as
  `{hash, key, size, modified}`, sorted by hash, only those whose key starts
  with `prefix` if it's given. `limit` defaults to 1000, at most 100000. Pass
  the response's `next` as `after` for the next page; it's `null` on the last
  page. `key` is null for a blob stored before keys were kept.
- `DELETE /blobs/{hash}` deletes a blob by its hash, for blobs whose key the
  caller doesn't know. The hash must be 64 lowercase hex characters.

`ant-archive` uses these to find and delete blobs that no placement points to.

What these routes send and take is in `ant-archive-storage-client`, which the
node depends on for it, never the other way.

## Namespaces

Blobs are in namespaces. `main` is ant-archive's, at the paths above. A system
namespace, named `.sys-` and lowercase letters or `-`, like `.sys-bootstrap`
where ant-backing-it-up keeps ant-archive-db's backups, is at
`/{namespace}/{storage_key}` and `GET /{namespace}/`. A user reaches only the
namespaces its line in the auth file grants, and gets 401 for any other; a
listing shows only its own namespace's blobs. A key in `main` can't start with
`.sys-` (400).

A blob takes at most 1 GiB, so a proxy in front of the node must take bodies of
that size: a backup is one blob, where ant-archive's are 4 MiB pieces.

However, it requires bytes that are encrypted, that is, the payload received
should be:

```txt
payload = cipher(cipher(plaintext, DEK), TEK)
```

where the "inner" is encrypted with the DEK, which is never exposed to the
storage node. Then, that is encrypted with a Transport Encryption Key (TEK) that
is ephemeral but just to ensure that the router service is sending only
encrypted content. The `payload` is directly stored and the TEK is discarded
from memory.

The main listening port is set via the `PRIMARY_PORT` environment variable, 3253
in the image.

## Metrics

There is a secondary HTTP server that serves Prometheus metrics from the
`METRICS_PORT` environment variable, not optional. The metrics are then at path
`/metrics`.

## Storage format

Similar to Git, stores files as _hashes_ of the input key, so an input key
`path/to/file.txt` (which has SHA256 `b2e9331d95ea683...`), gets stored in a
directory:

```fs
blobs/
  b2/
    e9/
      b2e9331d95ea683...
      b2e9331d95ea683....key
```

where directories are nested by the first two characters to prevent filesystem
slowdowns for massive directories, and `.key` holds the blob's key, for
listings. A system namespace's blobs are under `{namespace}/blobs/` beside
`main`'s, like `.sys-bootstrap/blobs/`.

The storage directory should be persisted if in a container (Docker volume) or
on local files. The directory is set by the `PERSIST_DIR` environment variable,
and all files will be stored underneath.

## Authentication

All callers use HTTP Basic authentication with a username and password. Valid
credentials are loaded from a file (local file, Docker secret file, etc.), at
`$TYPESOFANTS_SECRET_DIR/ant_archive_storage_auth.secret`, where
TYPESOFANTS_SECRET_DIR is an environment variable set to the directory of the
secret. For Docker deployments, `/run/secrets`.

The `ant_archive_storage_auth.secret` file must be formatted as a
newline-delimited file of `username:base64(sha256(password))` entries, to avoid
storing plaintext passwords at rest, each optionally followed by `:` and the
comma-separated namespaces the user may use. A line without them grants `main`.
Each new line represents a new authentication.
`ah tool ant-archive derive-node-auth <node>` prints a node's file.

For example, the username `user` with password `test-password`, sent as:

```txt
Authorization: Basic dXNlcjp0ZXN0LXBhc3N3b3Jk
```

would match the file:

```txt
user:xjiDP2m7+zwmevoKdENIEkNrjwioH9Jjxr5ocd5PEmU=
```

and `user:xjiDP2m7+zwmevoKdENIEkNrjwioH9Jjxr5ocd5PEmU=:.sys-bootstrap` would let
it into `.sys-bootstrap` only.
