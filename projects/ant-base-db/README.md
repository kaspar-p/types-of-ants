# ant-base-db

The image every typesofants database is built from, and its hand.

## The image

`ant-base-db:<postgres version>`, like `ant-base-db:18.7`: pgautoupgrade, pinned
to that release by digest. A database's Dockerfile is `FROM` it.

Its entrypoint, `ant-db-entrypoint.sh`, copies `/run/secrets` to
`/dev/shm/secrets`, in memory, readable by Postgres's own user, then runs
Postgres's. On a host, `/run/secrets` is the unit's systemd credentials,
readable only by the ant user, and the first start runs the migrations as
Postgres's user: they read a database's secrets from `/dev/shm/secrets`.

It's a local image, never pushed or pulled. `make -C projects/ant-base-db image`
builds it, tagged from the Dockerfile's `FROM` line. Each database's
`make release` runs it, so `ah build` and `ah deploy` of a database build it
too, incrementally, and `docker save` of the database's image carries its layers
to the hosts. Each database's `.anthill/dev.sh` and ant-data-farm's client's
tests build it the same way.

`make -C projects/ant-base-db hand HAND_OUTPUT_DIR=<dir>` builds the hand with
cross for arm64, where every database runs, against a glibc older than the
image's, and puts it in `<dir>`. Each database's `make release` puts it in its
build output, so every installation ships `ant-db-hand` beside its
docker-compose.yml, and `ah build` refuses a database without one.

## The hand

A database's hand is a second container in its Compose project, on the
database's own image, so its `pg_dump` is the server's. It runs the
installation's `./ant-db-hand`, mounted at `/usr/local/bin/ant-db-hand`, so a
version with a new hand recreates only the hand's container. Dev's, from
`.anthill/dev.sh`, is the build in the database's `build/dev`, as
`ANT_DB_HAND`. ant-data-farm's is
`ant-data-farm-hand`, in `projects/ant-data-farm/docker-compose.yml`, started by
ant-data-farm's `.anthill/run.sh`.

- **`GET /dump`** streams
  `pg_dump --create --clean --if-exists --serializable-deferrable` of the
  database. The status goes out with the first bytes: a pg_dump that fails
  before them is a 500, one that fails after breaks the transfer, so a part of a
  dump never looks like all of it.

- **`GET /ping`** answers 200 while the hand serves. `ant-db-hand health` asks
  it on `HAND_PORT`, as the database's identity, and exits 1 when it doesn't
  answer: the hand's Compose service's health check, in place of the image's
  own, which asks a Postgres in the same container, and the hand's has none.

A database with an identity's hand serves mutual TLS as the database
(`ant_base_db::serve`), admitting, in its role, `service.ant-backing-it-up`,
people (`user.*`) and the database's own identity, its health check; any other
caller is a 403. `/dump` serves `service.ant-backing-it-up`, `/query` people. A
hand without an identity, as in `ah dev`, serves plain HTTP to anyone, as dev's
database trusts every login. Its database's Consul registration's `hand_scheme`
says which, `https` or `http`, and `ant_library::http::Client::hand` calls it by
it.

Its environment:

| Variable                         |                                                                                           |
| -------------------------------- | ----------------------------------------------------------------------------------------- |
| `HAND_PORT`                      | its port, the database's `ports.hand`                                                     |
| `METRICS_PORT`                   | the database's `ports.metrics`, which the hand serves                                     |
| `DATABASE_HOST`, `DATABASE_PORT` | the database's unix socket, its directory, `socket/` in its PERSIST_DIR, and port         |
| `TYPESOFANTS_TLS_DIR`            | the database's identity, mounted read-only from the directory ant-host-agent's unit names |
| `ANT_DB_TLS_COPIES`              | the hand's copies of it, a tmpfs volume shared with the database                          |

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
  serves without TLS, and runs `pg_hba.dev.conf`, which trusts every login.
- **It renames** an older database's owner to `postgres` and its database to
  `typesofants`, every database's names, before pgautoupgrade, whose pg_upgrade
  logs in as `postgres`. No database has a password.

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
