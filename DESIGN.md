# Design: storage and backups

How the backup and object storage services fit together. For the platform
(build, secrets, systemd, Consul) see [docs/platform.md](docs/platform.md); for
the wider service list see [docs/developer-guide.md](docs/developer-guide.md).

Everything here is checked against code and `services.json` as of 2026-11-08.

## System diagram

```mermaid
flowchart LR
    internet((internet)) --> gw[ant-gateway<br/>nginx, antworker001]
    gw -- "/" --> fe[ant-looking-pretty]
    gw -- "/api" --> web[ant-on-the-web]
    web --> farm[(ant-data-farm<br/>antworker006)]

    bak[ant-backing-it-up<br/>antworker003] -- "pg_dump, through its hand" --> farm
    bak -- "PUT / list / DELETE<br/>bearer token" --> arc[ant-archive<br/>antworker004]
    bak -- "pg_dump, through its hand" --> adb
    bak -- "ant-archive-db's backups<br/>.sys-bootstrap, age" --> sn1
    arc --> adb[(ant-archive-db<br/>antworker006)]
    arc -- "PUT / GET / DELETE / list<br/>basic auth, TEK-wrapped" --> sn1[ant-archive-storage<br/>antworker003]
    arc --> sn2[ant-archive-storage<br/>antworker005]
    arc --> sn3[ant-archive-storage<br/>hisbaan01, friend-run]
    arc --> sn4[ant-archive-storage<br/>alex01, friend-run]

    mm{{ant-matchmaker<br/>Consul, every host}}
    arc -. resolve .-> mm
    bak -. resolve .-> mm
```

- The gateway only proxies the website and its `/api`. **ant-archive and the
  storage nodes are not on the internet**; they are reachable on the flat
  internal network, where every service does its own auth.
- Services find each other through Consul (`ant-matchmaker`). Storage nodes
  outside the home network are registered by hand, see
  [docs/adding-remote-ant-archive-storage.md](docs/adding-remote-ant-archive-storage.md).

## Hosts

From `services.json`. Only the services relevant here:

| Host         | Owner  | Runs                                   |
| ------------ | ------ | -------------------------------------- |
| antworker001 | home   | ant-gateway, ant-on-the-web            |
| antworker003 | home   | ant-backing-it-up, ant-archive-storage |
| antworker004 | home   | ant-archive                            |
| antworker005 | home   | ant-archive-storage                    |
| antworker006 | home   | ant-data-farm, ant-archive-db          |
| hisbaan01    | friend | ant-archive-storage                    |
| alex01       | friend | ant-archive-storage                    |
| greg01       | friend | nextcloud-webdav                       |

Every home host also runs ant-host-agent and an ant-matchmaker agent.

## Deployment

`services.json` is the source of truth for what runs where. It is read by:

- `ant_library::services::Services`, the shared model. A host with
  `inactive: true` or `auto_deployable: false` is skipped for builds and
  deployments.
- `anthill build` (`ah build`), to decide which architectures to build a project
  for: those of the deployable hosts that list it.
- `ant-zookeeper`, the deployment service, to decide which hosts get a new
  version (`routes/service.rs`, `pipeline/dag.rs`).
- `scripts/lib.sh`, for the shell deploy scripts.

When ant-zookeeper has artifacts of one version for every architecture a project
needs, it activates the revision and builds a pipeline:

```mermaid
flowchart LR
    subgraph beta [beta hosts]
        b1[replicate -> deploy -> verify]
    end
    gate{{beta -> prod gate}}
    subgraph prod [prod hosts, in waves of 1, 2, 4, 4, ...]
        p1[replicate -> deploy -> verify]
    end
    beta --> gate --> prod
```

- **Replicate** unpacks the build tarball, injects `.env` (including the
  instance's `additional_vars`) and a `VERSION` file, and sends it to the host,
  from a directory under ant-zookeeper's `tmp/` that's removed when the step
  ends.
- ant-zookeeper keeps a project's builds in `artifacts-db/` for its 4 newest
  activated revisions, its revision still collecting artifacts, and each
  revision a deployment can still need: one still running, failed or
  retryable, and on each resource the revision that finished there last and
  the one an unwind would put back (`src/artifacts.rs`). It removes the rest at
  each activation, and on startup also every file no artifact row names.
- **Deploy** calls `enable_service` on the host's ant-host-agent (port 3232),
  which installs to `~/service/<service_id>/<version>/` and restarts the systemd
  unit. A Docker project whose units didn't change keeps its unit running:
  the agent runs `docker-compose up --detach --wait` from the new installation,
  which recreates only the containers whose config or image changed, and
  brings the version before's up again if they don't come up healthy.
  `ah build` names a Docker project's image by its contents, `{{IMAGE}}` in
  its docker-compose.yml, so a version that builds the same image leaves its
  containers running.
- Each project has its own pipeline, so ant-archive and ant-archive-storage
  deploy independently, in no fixed order.
- Friend-run hosts (`hisbaan01`, `alex01`, `greg01`) are
  `auto_deployable: false`, so they never get automatic deployments. Their
  services are updated by hand.
- A database project (`archetype.postgres` in its anthill.json) gets a
  `database_migration` step per environment, after that environment's host
  deployment (`event_loop/migrate.rs`). `anthill build` packs the project's
  `migration_dir` into the artifact, and the step applies every file numbered
  above the highest `migration_seq`, each a `.sql` file, holding a Postgres
  advisory lock so two at once apply each migration once. ant-data-farm's
  image has no migrations: the step applies every one to a new database, and
  `ah dev` applies them to a dev one. The other databases' images still apply
  theirs on first start, through `docker-entrypoint-initdb.d`. Unwinding
  leaves migrations applied.
- A project's anthill.json `observability.log_metrics` (Vector transforms) gets
  an `observability_log_metrics` step per environment, after the hosts
  (`event_loop/observability.rs`). It puts the transforms in Consul KV at
  `typesofants/observability/log_metrics/{role}/{project}`, scoped to the role
  its services register with (the environment, or `infra`): renamed, reading
  only that role's log lines, their metrics tagged `role`. ant-lumberjack's
  consul-template renders every key into Vector's config and reloads it.
  `anthill build` packs the file and validates it with
  `ant-lumberjack/scripts/validate.sh log_metrics <file>`, each consumer's
  script taking the anthill.json field first; the tests next to it run with
  `ant-lumberjack/tests/run.sh`.
- `observability.alerts` (Prometheus rules) gets an `observability_alerts` step
  in prod only, after the hosts: one Prometheus evaluates every environment's
  series. It puts the rules at `typesofants/observability/alerts/prod/{project}`,
  groups named `{project}/{group}` and alerts labeled `project`. Alerts are
  named `{project}.snake_case.nested` (e.g. `ant-naming-domains.update.failing`),
  ant-zookeeper refuses others, except ant-monitor's platform-wide ones, named
  for what they're about (`host.down`). Their tests sit next to them as
  `<name>.test.yaml`, run with `ant-monitor/tests/run.sh`. ant-monitor's
  consul-template renders every key into one rules file and reloads
  Prometheus. `anthill build` validates it with
  `ant-monitor/scripts/validate.sh` (promtool). ant-monitor's own `alerts.yaml`
  holds the platform-wide alerts.
- `observability.metrics_scrape_jobs` (Prometheus `scrape_configs`) gets an
  `observability_metrics_scrape_jobs` step in prod only, after the alerts, for
  targets a project's own metrics port doesn't cover, like an exporter's
  probes. It puts the file as written at
  `typesofants/observability/metrics_scrape_jobs/{role}/{project}`. Jobs are
  named `{project}` or `{project} <more>`, ant-zookeeper refuses others, and
  find their targets with `server: "${CONSUL_ADDRESS}"`, which ant-monitor's
  prometheus.yml.ctmpl fills in with its Consul agent as it renders every key.
  A target serving mutual TLS gets a `tls_config` with `${TLS_DIR}`, filled in
  with ant-monitor's identity's directory, and
  `server_name: "service.{project}.${ROLE}"`, `${ROLE}` filled in from the key.
  `anthill build` validates it with `ant-monitor/scripts/validate.sh`
  (promtool); `ant-monitor/tests/run.sh` checks the targets.
- ant-zookeeper-db has no pipeline, it runs on the laptop and its migrations
  are applied by hand with `projects/ant-zookeeper-db/scripts/migrate.sh dev`.

## ant-archive: object storage

ant-archive is the router. It authenticates clients, encrypts, splits objects
into chunks and places copies on storage nodes. It keeps all metadata in
ant-archive-db. Storage nodes only hold bytes.

### Data model

```mermaid
flowchart LR
    bucket --> key
    key -- "current_object_id" --> object
    object --> chunk
    chunk --> shard
    shard --> placement
    placement -- "storage_key" --> blob[(blob on a storage node)]
```

- **Key**: the name a client uses. Points to at most one current object.
- **Object**: one uploaded version. A key overwritten twice has three objects.
- **Chunk**: a fixed-size slice of an object (4 MB in prod, 10 bytes in tests),
  so reads and writes use constant memory.
- **Shard**: what the redundancy scheme makes of a chunk, one per node. The
  `RedundancyScheme` trait covers replication and erasure coding; only
  `replication` with 3 copies is implemented.
- **Placement**: one shard on one storage node, under `storage_key`
  (`{object_id}-{chunk_index:08}-{shard_index}`).

### What `deleted_at` means

Every table has `deleted_at`; it means something different at each level.

| Table                            | Set when                          | Means                                                                     |
| -------------------------------- | --------------------------------- | ------------------------------------------------------------------------- |
| `archive_key`                    | client DELETEs the key            | key hidden from GET and listing. Cleared when the key is uploaded again   |
| `archive_object`                 | its key is deleted or overwritten | object is deletable from this moment; the vacuum grace period starts here |
| `archive_placement`              | the vacuum removed the blob       | blob is gone from the node; no longer counts towards node usage           |
| `archive_chunk`, `archive_shard` | never                             | unused                                                                    |

An object is **referenced** while some key's `current_object_id` points to it.
Everything else (deleted keys, overwritten versions, abandoned uploads) is
garbage for the vacuum.

### Encryption

See [projects/ant-archive/README.md](projects/ant-archive/README.md). In short:
each object has its own data key (DEK), stored in the DB encrypted by a key
encryption key (KEK). Chunks are encrypted with the DEK, then wrapped with a
per-request transport key (TEK) on the way to the storage node, which checks and
discards it. Storage nodes never see plaintext or the DEK. Because every object
has its own DEK, identical data is never deduplicated.

### Placement and capacity

Each storage node has a `capacity_bytes` in `archive_storage_node`, counted in
shard bytes. A node qualifies for a new object while
`bytes_stored_on_node + bytes_per_node <= capacity_bytes`. Capacity `0` or
`is_active = false` takes a node out of placement.

- `bytes_per_node` is what one node stores for the object: for each chunk the
  chunker will produce (`Chunker::ciphertext_sizes`, plaintext plus a 16-byte
  AES-GCM tag), one shard of `RedundancyScheme::shard_size` bytes.
- `bytes_stored_on_node` sums `archive_shard.shard_size_bytes` over every
  placement on the node not yet purged, including garbage, because garbage is
  still on disk until the vacuum removes it.
- Files on the node are slightly larger than shard bytes: the transport
  encryption adds 28 bytes and the blob format 1 byte per blob.

### Uploads

```mermaid
sequenceDiagram
    participant C as client
    participant A as ant-archive
    participant D as ant-archive-db
    participant S as storage nodes
    C->>A: PUT /o/{bucket}/{key}
    A->>D: insert pending object (key row created if new)
    loop each chunk
        A->>S: PUT shard (3 nodes)
        Note over A,S: blob is written BEFORE its placement row
        A->>D: upsert placement
    end
    A->>D: complete: key points to new object,<br/>previous object marked deleted_at
    A-->>C: 201
```

A failed write to a node retries on a replacement node, which can leave a
partial blob on the failed node with no placement row. The vacuum's orphan pass
cleans those up.

### Reads

For each chunk, ant-archive fetches shards (data shards first) until it has
`min_shards_to_reconstruct` good ones. A shard is skipped, and the next node
tried, when the node is not in service discovery, when a request to the node
fails, when the node has no blob for it, or when its SHA-256 doesn't match the
checksum recorded at upload. The chunk is then decrypted with AES-GCM, which also
rejects tampered or truncated data.

### Vacuum

`POST /vacuum` (any valid bearer token) and a loop in `main.rs` every 10 minutes
both call `routes::vacuum::vacuum`. It is a reconciliation loop: each pass moves
the storage nodes towards what the DB says, and anything it can't finish is
retried by a later pass.

1. **Purge garbage.** For each placement of an unreferenced object untouched for
   longer than the grace period (1 hour in prod), delete the blob by
   `storage_key` and set the placement's `deleted_at`. A 404 counts as gone.
2. **Delete orphans.** For each node, list its blobs (by hash) and delete any
   whose hash matches no unpurged placement, once older than the grace period.
   The grace period protects uploads in progress, whose blob exists before its
   placement row.
3. **Skip when idle.** A pass skips if `last_activity` in the DB is unchanged
   since the last pass and that pass left nothing deferred or failed.

ant-archive instances are interchangeable routers, so the vacuum's state lives
in the `archive_job` row `vacuum` in ant-archive-db, not in memory. A pass first
takes the row's lease for its `instance_id`; if another instance holds an
unexpired lease, it reports `already_running` and does nothing. The lease lasts
an hour, so a crashed instance's lease is taken over after that. Releasing the
lease records the `last_activity` the pass saw and whether it was clean, which
the next pass on any instance uses to decide whether to skip.

Node failures are reported in the response and retried; only DB errors fail the
pass.

## ant-archive-storage: storage nodes

See
[projects/ant-archive-storage/README.md](projects/ant-archive-storage/README.md).
Blobs live at `blobs/{h[0..2]}/{h[2..4]}/{h}` where `h = sha256(storage_key)`.
The key itself is not stored, so `GET /` lists hashes (sorted, paginated with
`after` and `limit`) and `DELETE /blobs/{hash}` deletes by hash. Callers use
HTTP Basic auth against `ant_archive_storage_auth.secret`.

Assume a storage node can be offline, or lose its data, at any time,
especially friend-run ones. Corruption is caught on read by the shard checksums.

## ant-backing-it-up: database backups

```mermaid
sequenceDiagram
    participant L as loop in main.rs
    participant B as ant-backing-it-up
    participant F as ant-data-farm
    participant A as ant-archive
    L->>B: POST /backup (hourly)
    B->>F: pg_dump to a local file
    B->>A: PUT ant-backing-it-up/backups/{project}/pgdumpbackup...
    B->>B: delete the local file
    B->>A: list prefix, rotate, DELETE unused keys
```

ant-archive-db's backups aren't in ant-archive, which reads every object through
ant-archive-db: they're on the storage nodes, in the `.sys-bootstrap` namespace,
encrypted to the Keychain identity, with the same keys, rotation and metrics
(`src/storage_nodes.rs`,
[the design](docs/design/2026-12-24-archive-db-backups.md)).
`ah tool ant-archive fetch-db-backup` reads one back.

Rotation (`src/slots.rs`, `src/rotation.rs`) keeps the newest backup in each of
the 6 most recent hours, 4 six-hour blocks, 7 days, 5 weeks and 6 calendar
months that have a backup (UTC; weeks start Thursday, aligned to the Unix
epoch). At most 28, about 21 in steady state. Periods are fixed windows of time,
so a backup deleted now is never one a later run would want, and if backups
stop, nothing is rotated away. `POST /clean` runs rotation alone.

Deleting a backup only soft-deletes its key in ant-archive; the space, and
ant-archive-db's rows for it, come back when the ant-archive vacuum purges it.
For a database that dumps to 500 MB, expect about 12 GB of backups, so about 36
GB of raw disk across storage nodes with 3 copies.

## Conventions seen in this area

- Errors are logged with an `ANT-ERR-NNN` code that is unique across the whole
  repo, one per call site, so a log line leads to exactly one place. A new code
  takes the highest number in use plus one.
- `.expect()` is for invariants the compiler can't prove. Anything that can
  actually fail maps to an error that becomes a 500.
- Code is formatted with `cargo fmt`, which uses each crate's edition.
- Integration tests run real services: an embedded Postgres, a Consul agent, and
  real storage nodes on local ports
  (`ant-archive/tests/integration/fixture.rs`).
- Where a real dependency is too heavy, a trait with an in-memory fake is used
  (`EmailSender`, `Dns`, `BackupStore`).
