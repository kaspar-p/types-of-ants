# Database hands

A database's backups are taken by a `pg_dump` that is, by construction, the
same build as the server it dumps. Each database runs a second container, its
hand, from its own image, and ant-backing-it-up asks the hand for the dump.

## Why

ant-backing-it-up used to run `pg_dump` itself, whatever version its host had
installed by hand (`docs/libre-notes.md`). `pg_dump` refuses a server newer
than itself, so moving ant-data-farm to Postgres 18 broke every backup until a
client was installed.

## How it works

### ant-base-db: one image for every database

`projects/ant-base-db/Dockerfile` is pgautoupgrade, pinned by tag and digest to
one Postgres release, with `ant-db-hand` copied in. `make image` builds it as
the local image `ant-base-db:<postgres version>`, the version read from the
Dockerfile's `FROM` line. Every database runs on an arm64 host, so the hand is
built natively in an arm64 Rust container. A database's Dockerfile is
`FROM ant-base-db:18.7` plus its migrations, and its `make release`, which
`ah build` runs, builds the base image first. Nothing is published: `docker
save` of the database's image carries the base's layers to the hosts.

`POSTGRES_VERSION` in `projects/ant-library-test/src/db.rs` names the same
release, so tests run the Postgres prod runs.

### The hand

`ant-data-farm-hand`, in the shared Compose file
(`projects/ant-zookeeper/dev-fs/dev-fs/envs/docker-compose.yml`), runs
`ant-data-farm:{{VERSION}}` with `entrypoint: ["ant-db-hand"]`: the database's
own image, so the two always deploy together on the same `pg_dump`.
ant-data-farm's `.anthill/run.sh` starts both. The hand reaches Postgres at
`ant-data-farm:5432` on the Compose project's network, with the database's
secrets.

`GET /dump` streams `pg_dump --create --clean --if-exists
--serializable-deferrable` as the response, never touching disk. The status
goes with the first bytes: a `pg_dump` that fails before them is a 500, one
that fails after breaks the chunked body, so the caller never takes a part of
a dump for all of it.

`POST /query` runs one read-only query, for `ah tool db query` and `ah tool db schema`, on a hand given a
query role: only ant-data-silo's, see `2026-12-24-data-silo.md`.

### Ports and discovery

ant-data-farm's `anthill.json` declares `"hand": 3273` and `"metrics": 3274`,
both served by the hand. `Ports.hand` becomes `{PROJECT}_HAND_PORT` for the
Compose file, and ant-host-agent registers it in Consul as the database's
`hand_port` meta, next to `metrics_port`. `ServiceDiscovery::resolve_hand`
reads it: the database's address, at its `hand_port`, in the caller's role.

### Auth

Like ant-archive's: `Authorization: Bearer <token>`, hashed with
`ant_library::crypto::make_token_hash` and looked up to name the client. The
hand has no database, so the hashes are a secret, `ant_db_hand_clients`, one
`client_id:token_hash` line per client, shared by every hand. ant-backing-it-up
holds its token as `ant_db_hand_token`. A missing or unknown token is a 401; a
client a route doesn't serve is a 403. `/dump` serves only
`ant-backing-it-up`.

### ant-backing-it-up

For each of `SOURCE_PROJECTS`, `hand::dump` finds the database's hand in Consul
and streams `/dump` to the local file it uploads to ant-archive, as before. A
broken transfer or an error status fails the backup and leaves no file. It runs
no `pg_dump` and holds no database's password.

### Observability

- **Metrics:** `ant_db_hand_*` on the database's metrics port, so Prometheus's
  `services` job scrapes them as `job="ant-data-farm"`, and the scrape-target
  alert covers a hand that's down. Besides the HTTP metrics,
  `ant_db_hand_dumps_total{result}` counts dumps that were `complete` or
  `failed`, since one that breaks partway is a 200, and
  `ant_db_hand_dump_bytes_total` the bytes sent.
- **Logs:** the container's, as `app="ant-data-farm-hand"`. In
  `projects/ant-lumberjack/roles.yaml.ctmpl`, a `-hand` container that isn't a
  Consul service takes its database's role.

### Tests

- `projects/ant-base-db/tests/integration/dump.rs`: auth (401s, 403), a dump
  that restores into another server, and `pg_dump` failing before and after
  its first bytes, with the dump metrics.
- `projects/ant-backing-it-up/tests/integration/hand.rs`: the whole dump is
  written; an error status and a broken transfer leave no file.
- `projects/ant-library/tests/integration/sd.rs`: `hand_port` meta, and
  `resolve_hand` in and out of the caller's role.
- `projects/anthill-manifest`: `ports.hand` becomes `{PROJECT}_HAND_PORT`.
- `projects/ant-lumberjack/tests/labeled.test.yaml`: a hand's lines have its
  database's role.

## Later

- **amd64,** once a database runs on an x86 host: a second Makefile target and
  `--platform` in `projects/ant-base-db/Makefile`.
- **ant-archive-db and ant-zookeeper-db** build on `ant-base-db` and get hands
  when they're upgraded. ant-backing-it-up still backs up only its
  `SOURCE_PROJECTS`; finding every database with a `hand_port` in Consul
  instead needs rotation to accept any project.
- **Upgrades:** `pg_upgrade` in the hand could replace pgautoupgrade's
  entrypoint.
- **A dump the caller abandons** kills `pg_dump` and is counted in neither
  result.
