# ant-archive

A file storage service for typesofants usage. The `ant-archive` is the routing
and webservice layer, receiving and authenticating user requests and streaming
reads from storage services. Stores file metadata in `ant-archive-db`.

## Encryption

Plaintext is given to the ant-archive service, which encrypts with a unique
per-object Data Encryption Key (DEK) and unique nonce. The nonce is prefixed
onto the bytes of the ciphertext and sent to the storage node, so it doesn't
have to be stored.

The DEK is stored in the database but encrypted with a Key Encryption Key (KEK),
so that we can rotate the DEKs without needing to stream large objects and
re-encrypt them, we can just re-encrypt the DEK.

## Terminology

- **Object**: The logical blob of bytes that a user read/writes to the service
  via PUT/GET
- **Chunk**: A 4MB slice of the object, purely to ensure that all reads/writes
  can be done with constant memory size.
- **Shard**: A chunk, but potentially many copies of that chunk (many _shards_)
  are sent to distinct storage nodes. Purely to service the redundancy scheme.

## API

What it sends and takes is in `ant-archive-client`, which ant-archive depends on
for it, never the other way. The wire stays backwards compatible: a field added
to a response is read as its default from an ant-archive that doesn't send it
yet.

- `PUT`, `GET`, `DELETE /o/{bucket_id}/{*key}`: an object's bytes.
- `GET /buckets`: the client's buckets.
- `GET /m/objects/{bucket_id}[/{*prefix}]`: the bucket's current objects, sorted
  by key, with their size, chunks, strategies and KEK.
- `GET /m/object/{object_id}`: any object, current or not, with `deleted_at` set
  once its key was deleted or overwritten.
- `GET /m/chunks/{object_id}`: its chunks, each shard and the storage nodes it's
  placed on.
- `GET /m/nodes`: every storage node, its capacity, and the shard bytes placed
  on it that the vacuum hasn't purged, with the room uploads in progress hold on
  it, as placement counts them.
- `POST /vacuum`: a vacuum pass now.

A client with `archive_client.capability_can_read_all_metadata`, like
ant-archive-fe, gets every bucket from `/buckets` and may list any bucket's
objects. `/m/object`, `/m/chunks` and `/m/nodes` are only for such a client, 403
for others.

### Pages

`/buckets`, `/m/objects`, `/m/chunks` and `/m/nodes` answer 100 at a time to a
caller that sends `?next_token=`, empty for the first page. The response's
`x-ant-next-token` header is the next page's token, absent on the last page. A
token is base64url JSON of the last item's sort key, unsigned. `/buckets` and
`/m/objects` answer everything at once without a `next_token`, as they did
before they paged.

## Replication

An upload places each chunk on `ANT_ARCHIVE_REPLICATION_FACTOR` storage nodes, 3
when it's unset, and is refused with 507 when fewer nodes have room. Dev and
beta run one storage node, so `.anthill/dev.sh` and beta's `build.cfg` set it
to 1. A read takes any one copy,
whatever factor the object was written with.

An upload reserves room on its nodes for all of its shards before the first
byte, in `archive_reservation`, so uploads placed at the same time, on any
instance, never fill a node past its capacity. Completing frees the reservation,
and an upload that never completes holds it until the vacuum purges its object.

## Storage nodes

The `ant-archive-storage` project is the storage node service.
