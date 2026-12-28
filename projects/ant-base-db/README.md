# ant-base-db

The image every typesofants database is built from, and its hand.

## The image

`ant-base-db:<postgres version>`, like `ant-base-db:18.7`: pgautoupgrade, pinned
to that release by digest, with `ant-db-hand` on its `PATH`. A database's
Dockerfile is `FROM` it plus its migrations.

Its entrypoint, `ant-db-entrypoint.sh`, copies `/run/secrets` to
`/dev/shm/secrets`, in memory, readable by Postgres's own user, then runs
Postgres's. On a host, `/run/secrets` is the unit's systemd credentials,
readable only by the ant user, and the first start runs the migrations as
Postgres's user: they read a database's secrets from `/dev/shm/secrets`.

It's a local image, never pushed or pulled. `make -C projects/ant-base-db image`
builds the hand natively in an arm64 Rust container, since every database runs
on an arm64 host, then the image, tagged from the Dockerfile's `FROM` line. Each
database's `make release` runs it, so `ah build` and `ah deploy` of a database
build it too, incrementally, and `docker save` of the database's image carries
its layers to the hosts. ant-data-farm's `.anthill/dev.sh` and its client's
tests build it the same way.

## The hand

A database's hand is a second container in its Compose project, on the
database's own image, so its `pg_dump` is the server's. ant-data-farm's is
`ant-data-farm-hand`, in `projects/ant-data-farm/docker-compose.yml`, started by
ant-data-farm's `.anthill/run.sh`.

- **`GET /dump`** streams
  `pg_dump --create --clean --if-exists --serializable-deferrable` of the
  database. The status goes out with the first bytes: a pg_dump that fails
  before them is a 500, one that fails after breaks the transfer, so a part of a
  dump never looks like all of it.

- **`GET /ping`** answers 200 while the hand serves, with no token.
  `ant-db-hand health` asks it on `HAND_PORT` and exits 1 when it doesn't
  answer: the hand's Compose service's health check, in place of the image's
  own, which asks a Postgres in the same container, and the hand's has none.

Every other route takes `Authorization: Bearer <token>`. The token is hashed
with `ant_library::crypto::make_token_hash` and looked up in
`HAND_CLIENTS_FILE`, one `client_id:token_hash` line per client, the
`ant_db_hand_clients` secret. A missing or unknown token is a 401, a client the
route doesn't serve a 403. `/dump` serves `ant-backing-it-up`, whose token is
its `ant_db_hand_token`.

Its environment:

| Variable                                 |                                                                                           |
| ---------------------------------------- | ----------------------------------------------------------------------------------------- |
| `HAND_PORT`                              | its port, the database's `ports.hand`                                                     |
| `METRICS_PORT`                           | the database's `ports.metrics`, which the hand serves                                     |
| `DATABASE_HOST`, `DATABASE_PORT`         | the database's unix socket, its directory, `socket/` in its PERSIST_DIR, and port         |
| `POSTGRES_DB_FILE`, `POSTGRES_USER_FILE` | the database and its owner, as the Postgres image takes them                              |
| `HAND_CLIENTS_FILE`                      | its clients                                                                               |
| `TYPESOFANTS_TLS_DIR`                    | the database's identity, mounted read-only from the directory ant-host-agent's unit names |
| `ANT_DB_TLS_COPIES`                      | the hand's copies of it, a tmpfs volume shared with the database                          |

## TLS

A database whose anthill.json has `tls` gets an identity from ant-notary
(`docs/design/2026-12-13-mtls.md`, Postgres, without `NoTls`). Postgres refuses
a key file its own user doesn't own, and reads its SSL files only at start and
on a reload, so the hand stands between the two:

- **It copies** `cert.pem`, `key.pem` and `roots.pem` from `TYPESOFANTS_TLS_DIR`
  into `ANT_DB_TLS_COPIES`, owned by `postgres` and 0600, each written beside
  and renamed into place. The volume is a tmpfs, so the key is never on disk.
- **It reloads** the database, `select pg_reload_conf()`, after each copy, and
  looks for new files every minute (`src/identity.rs`). ANT-ERR-222 is a copy
  that failed, ANT-ERR-223 a reload; both try again.
- **ant-db-entrypoint.sh** turns on `ssl` with the copies once they're there.
  Without an identity, as in `ah dev`, whose directory is empty, the database
  serves without TLS, and runs `pg_hba.dev.conf`, which logs a TCP client in
  with its password.

Every database with an identity runs `pg_hba.conf`, the image's: over TCP, a
client logs in only by its certificate, as the role it names; the unix socket
lets anyone in. The hand logs in through the socket, needing no password, and at
its start makes ant-zookeeper's role, a member of the owner, which ant-zookeeper
migrates as (`src/admin.rs`; ANT-ERR-225 is a try that failed, which it makes
again). The tests run `pg_hba.conf` too (`ant-library-test`'s `TestDatabase`,
which listens on a socket of its own).

## Observability

- **Metrics:** `ant_db_hand_*`, served on the database's metrics port, so
  Prometheus scrapes them as the database's job, `job="ant-data-farm"`. Next to
  the HTTP metrics every service has, `ant_db_hand_dumps_total{result}` counts
  dumps by how they ended (`complete` or `failed`: a dump that breaks partway
  was a 200), and `ant_db_hand_dump_bytes_total` the bytes sent.
- **Logs:** the container's, as `app="ant-data-farm-hand"`. ant-lumberjack gives
  a `-hand` container its database's role, so `ah tool logs ant-data-farm-hand`
  reads them.

## Tests

`cargo test -p ant-base-db` runs the hand against the tests' Postgres, the same
18.7, with its own `pg_dump`, and against scripts standing in for a `pg_dump`
that fails.
