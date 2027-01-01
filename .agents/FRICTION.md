# Friction

Every stumble an agent makes: terms used for two things, names that say
something other than what the thing is, things that at first glance weren't
what they turned out to be, commands that failed the first time, and whatever
got in the way of a fast loop. Each is a candidate for a rename, a doc line or a
tool. Missing production data and open questions go in `UNCLEAR.md` instead.

## Names and terms

- [ ] `env` **`ah deploy` builds the working tree, not a commit.** Sessions
      share one checkout with dozens of files modified and staged by others,
      including ant-library, so deploying from it ships their unfinished
      work. Deploy from `git worktree add --detach <dir> <sha>` instead.
      Seen 2026-12-31 1x.

- [ ] `env` **Others' staged files ride along in a plain `git commit`.** The
      shared index held 65 files staged by another session. `git commit
      --only -- <paths>` commits only the named paths and leaves the rest
      staged. Seen 2026-12-31 1x.

- [ ] `env` **`cargo fmt --all` rewrites files nobody touched.** About twenty
      files across ant-base-db, ant-who-tweets, ant-zookeeper and others aren't
      rustfmt-clean, so formatting the workspace after a sweep mixes their
      reformatting into the diff. `rustfmt <file>` on the changed files only
      avoids it. Seen 2026-12-31 1x.

- [ ] `knowledge` **consul-template renders once before a file has been read.**
      `file` returns "" on that first pass, so a path built from one file's
      contents, like ant-lumberjack's `generations/<name>/cert.pem`, names a
      file that doesn't exist and logs `[ERR] watcher reported error` (`-once`
      exits on it). Guard with `{{ if $name }}`: a render missing data is never
      written. Seen 2026-12-31 1x.
- [ ] `knowledge` **Loki "reads its certificate on every handshake" only with
      SNI.** dskit sets exporter-toolkit's reloading `GetCertificate`, then
      calls `ServeTLS(l, certPath, keyPath)`, which loads `Certificates` once;
      `crypto/tls` uses `GetCertificate` only when `Certificates` is empty or
      the hello names a server. Dials by IP, like ant-host-agent's probe of
      127.0.0.1, get the start-time certificate. `tls.not_reloaded` fired for
      ant-sawmill on antworker005. Seen 2026-12-31 1x.
- [ ] `knowledge` **node_exporter's `pressure` collector is enabled and fails
      on every host.** The kernel (6.1.54-10001) has `CONFIG_PSI=y` with
      `CONFIG_PSI_DEFAULT_DISABLED=y` and the boot line lacks `psi=1`, so
      `/proc/pressure` doesn't exist. `node_scrape_collector_success{collector=
      "pressure"}` is 0 everywhere and nothing alerts on it; `count by` over it
      reads 1 and looks healthy. Seen 2026-12-31 1x.
- [ ] `knowledge` **`cp -p` into a worktree hid a change from cargo.** The
      copied script kept an mtime older than the last build, so `include_str!`
      wasn't rebuilt and the test ran the old script. `touch` it. Seen
      2026-12-31 1x.
- [ ] `bug` **`ah tool metrics names` anchors its regex.** Its help's example
      `"probe_|ant_gateway"` reads as a substring match, but `node_scrape`
      matches nothing; `.*success.*` is needed. Seen 2026-12-31 1x.
- [ ] `knowledge` **Consul's gauges are under the host's name.** Without
      `telemetry { disable_hostname = true }` they're
      `consul_antworker001_autopilot_healthy` (1), and the unprefixed
      `consul_autopilot_healthy` sits at its registered default, 0, on every
      server. It reads like an unhealthy cluster. Seen 2026-12-31 1x.

- [ ] `knowledge` **Compose's config hash includes the image's tag.** The same
      image under `ant-data-farm:one` and `ant-data-farm:two` hashes
      differently, so a tag carrying `{{VERSION}}` recreates the container on
      every version even when the image is identical. Seen 2026-12-31 1x.

- [ ] **`ant-data-farm-client`'s crate is `ant-data-farm`.** `cargo -p
      ant-data-farm-client` fails with "did not match any packages", and
      `projects/ant-data-farm` is the database itself, not the crate. Seen
      2026-12-26 1x.
- [ ] **Ops' "DB queries per API request" counts transactions.** It is
      `xact_commit` over requests, and a query outside a transaction is one, so
      it reads like a query count but isn't per-query time or a query count.
- [ ] **The gateway's request time on a STALE cache hit isn't the visitor's
      wait.** nginx logs about 0.6s for STALE answers, the time to refresh the
      cache in the background; over HTTP/2 the visitor gets the stale page in
      milliseconds. I first reported it as visitors waiting 0.6s.
- [ ] **"The database is slow" was the CPU.** Queries were all buffer hits;
      the same query takes 2.4ms back to back and 11ms (p50) 300ms apart,
      because `schedutil` lets an idle Cortex-A53 drop to 100MHz. Postgres
      timing alone can't tell the two apart.
- [ ] **A released ant's `ant_content_hash` isn't its release order.** New
      releases are inserted without a hash, so `order by ant_content_hash nulls
      first` puts them first, and the frontend's own sort is still needed.
- [ ] **`get_all_released` and the unreleased and declined listings read every
      ant.** Their names read like filtered queries; they filtered `get_all` in
      Rust (fixed 2026-12-23).
- [ ] **`released-ants` takes `?page=` and ignores it.** It answers every
      released ant with `hasNextPage: false`, while `unreleased-ants` pages by
      `?page=` and `declined-ants` pages by a JSON body on a GET.
- [ ] **The test database has more than a page of declined ants.** Over 1,000,
      so page 0 has a next page; a test assuming one page fails.

- [ ] **`alter database ... set search_path` reaches only later sessions.**
      `001_bootstrap_schema.sql` sets it, so a connection opened before
      migrations can't see `ant_release`. Opening a pool's idle connections at
      build broke every test on a fresh database until migrations ran first.

- [ ] **`latest-ants`' `date` is whole seconds, its ants' release dates
      aren't.** `LatestAntsResponse.date` is `ts_seconds`, while each ant's
      `release.createdAt` keeps the database's microseconds, so the same instant
      compares unequal.

- [ ] **`node_cpu_scaling_frequency_hertz` reads high on idle hosts.** The
      scrape wakes the CPU it measures, so it shows about 1GHz while a request
      arriving after idle gets 100 to 250MHz. Only a burst timed after idle
      (`ah system probe --test performance_approximately.cpu`) shows it.
- [ ] **bb8's `Pool` doesn't hand back its manager.** Anything the manager
      records, like connection hold times, has to be kept next to the pool
      (`ConnectionPool` holds `held_seconds` for this).
- [ ] **`print_request_response` looked like it slowed every response.** It
      collects every body, but axum's `Json` bodies are already one chunk, so
      for ant-on-the-web it costs next to nothing. It would hold a streamed
      body in memory.

- [ ] **"Page time" for `/` is mostly the prober.** 743 of 745 home page
      requests in 3 hours came every ~15s, the blackbox probe of
      www.typesofants.org. The Frontend row's page time is the probe's, after
      15s idle each time, not visitors'.
- [ ] **The page time p50 of 0.88s was really 0.68s.** The duration buckets
      double (320, 640, 1280 ms), and histogram_quantile interpolates inside
      640-1280. Logs' `latency=` are exact; check them before trusting a
      quantile.
- [ ] **A "fixed grid" isn't fixed columns.** Grid rows are shared across
      columns, so every wrapped ant name left a gap beside it in every other
      column, not only an opened one. I described it to the user as gaps only
      on opening.
- [ ] **ant-worker-process-exporter is committed but not running.** d20b792
      reads as if each host exports per-program CPU, but it was never
      deployed: `namedprocess_*` matches nothing in Prometheus.
- [ ] **prom-client writes `le` first, prometheus_client (Rust) last.** A
      test matching `name_bucket{labels,le=` works for one and not the other;
      match the labels anywhere in the line.
- [ ] **`import { z } from "zod/mini"` ships all of zod/mini.** Turbopack can't
      tree-shake the `z` object, so the home page's scripts grew from 749 KB to
      845 KB, JSON Schema and all. `import * as z from "zod/mini"` shipped 61 KB.
- [ ] **Forced-break columns aren't "exactly today's look".** They keep each
      column's ants and height, but CSS columns are all one width, where the
      flex columns were each as wide as their longest name.
- [ ] **`import { z } from "zod/mini"` ships all of zod/mini.** Turbopack can't
      tree-shake the `z` object, so the home page's scripts grew from 749 KB to
      845 KB, JSON Schema and all. `import * as z from "zod/mini"` shipped 61 KB.
- [ ] **Forced-break columns aren't "exactly today's look".** They keep each
      column's ants and height, but CSS columns are all one width, where the
      flex columns were each as wide as their longest name.
- [ ] **blackbox_exporter's User-Agent is `Blackbox-Exporter/0.28.0`, hyphenated.**
      I wrote `Blackbox Exporter/` from memory, in the code and in its test, so
      the test passed and prod counted every probe as a visitor. Running the
      exporter against a listener showed the real header.
- [ ] **The gateway's access log is JSON, so `--grep '"GET / '` finds nothing.**
      I took that for "the gateway doesn't ship its logs". It does, one JSON
      object a line with `user_agent`, `cache` and `request_time`; grep a
      field instead, like `--grep '"uri":"/",'`.

- [ ] **ant-archive can't run in dev, so ant-archive-fe has nothing to show.**
      `ah dev ant-archive` refuses without `ant_archive_kek`,
      `ant_archive_tek` and `ant_archive_storage_client_auths` in secrets/dev,
      which nothing makes. (env)

- [ ] **Dev ant-archive-db's migration sequence was one ahead of its rows.** 12
      migrations recorded, `migration_migration_seq_seq` at 13, so
      `apply_pending` refused ("would record the next migration as 14, not
      13"), naming the `setval` that fixed it. What consumed 13 is unknown, an
      insert into `migration` that rolled back. (data)
- [ ] **`phonenumber::parse` with a default country rewrites a fake `+1`
      number.** (knowledge) Given `Some(Id::US)`, `+1 (111) 222-3333` parses
      to `+112223333`: no area code starts with 1, so it strips that 1 as the
      national prefix, even after `+1`. Given `None` it doesn't. I first
      passed US for everything and broke seven tests. Seen 2026-12-25 1x: a
      test typing the fixture's number as `(111) 222-3333`, without `+1`, got
      400; the fixture's fake area code is the trap.

- [ ] `bug` **`AntId` and `UserId` can't be bound to a `uuid` parameter.**
      `lib::Id` derives `ToSql`/`FromSql` without `#[postgres(transparent)]`,
      so binding `&Some(ant_id)` fails at run time with "cannot convert between
      ... Id and the Postgres type uuid"; every query binds `.0` instead. Seen
      2026-12-30 1x.

## Commands

- [ ] `bug` **`bin/ah` says it rebuilds anthill when it changed, and doesn't.**
      It only execs `target/debug/anthill`. A deploy from a tree whose
      docker-compose.yml already named `{{IMAGE}}` ran an `ah` built before
      `ah build` filled it in, and ant-monitor-fe's prod replication failed:
      "names variables nothing defines in prod: IMAGE". Seen 2026-12-31 1x.

- [ ] `env` **The laptop's launchd tailscaled can't read the repository.**
      tailscaled reads its config's `AuthKey` file at every start, logged in
      or not, and macOS refuses a root daemon files under `~/Desktop`
      ("operation not permitted"), so it exited at start and the laptop left
      the tailnet. The Linux container tests can't see it. Seen 2026-12-31 1x.
- [ ] `knowledge` **A leaving Consul agent can register its services
      again.** On SIGTERM with `leave_on_terminate`, the server deregisters
      the node, then the leaving agent's last anti-entropy sync puts the node
      back with its services and no serfHealth. One look at the catalog after
      a stop says the services stayed; only watching it throughout shows the
      gap (`ant-matchmaker/tests/restart.sh`). Seen 2026-12-31 1x.
- [ ] `bug` **anthill's tailnet tests fail in a full `cargo test`.**
      `remove_deletes_the_node_by_name` and both `rotate_api_key_*` panic at
      `tailnet.rs:635` reading the throwaway headscale's first line, and pass
      with `cargo test tailnet` alone. Seen 2026-12-31 1x.

- [ ] `knowledge` **`ah tool logs --to` takes no fractional seconds.**
      `--to "2026-12-31 11:45:53.4"` is refused; RFC 3339 like
      `2026-12-31T11:45:53.4Z` works. Seen 2026-12-31 1x.
- [ ] `knowledge` **`ah tool logs` reads one environment per call.**
      `ant-data-farm:prod ant-data-farm:beta` is refused, and leaving the
      environment off means prod: run one call per environment.
      Seen 2026-12-31 1x.

- [ ] `env` **`ah dev ant-siren` stayed in the foreground and wrote no
      `dev-fs/processes/ant-siren.log`.** CLAUDE.md says it logs there and
      prints a `kill` command; run as `ah dev ant-siren | tail -5` it never
      returned and printed nothing, though ant-siren came up.
      Seen 2026-12-30 1x.

- [ ] `bug` **`bin/ah` says it rebuilds anthill, and doesn't.** Its comment
      still says "Rebuilds anthill when it changed", but since bd34fadb it only
      execs `target/debug/anthill`, so `ah curl` kept failing after the fix to
      its bug was committed, until `cargo build -p anthill`. Seen 2026-12-29 1x.
- [ ] `name` **ant-host-agent's routes are `/service/service` and
      `/secret/secret`.** The handlers are written as `/service` and `/secret`
      and nested under their module's name, so `DELETE /service` answers 404.
      The 404 lists the routes. Seen 2026-12-29 1x.
- [ ] `env` **A retired service's `~/persist/<service>` can't be removed
      over ssh.** The directories are root's, and on antworker002 so is
      `~/persist`; `ant` has no sudo without a password, and
      `DELETE /service/service` keeps the data on purpose. ant-fs's stayed on
      antworker002 and 004. Seen 2026-12-30 1x.
- [ ] `bug` **`service_registration_returns_400_path_traversal_service_id`
      flakes.** In a full `cargo test -p ant-host-agent --test integration`
      its request failed to send (`axum_test_client.rs:127`, the `send`
      unwrap); alone, and in the next full run, it passed. Seen 2026-12-30 2x.
- [ ] `bug` **ant-host-agent's bouncer tests flake with enable answering
      400.** `cargo test -p ant-host-agent --test integration -- bouncer`
      failed a different test in 2 of 7 runs, each at its first `enable`
      (400 for 200), while each fixture's Consul logged ANT-ERR-046 and was
      still electing a leader. Seen 2026-12-31 1x.
- [ ] `knowledge` **`ah tool secret` can't delete a secret.** A retired
      service's secrets were taken out of secrets-db by removing
      `projects/ant-zookeeper/dev-fs/dev-fs/secrets-db/<env>/<name>.secret.age`.
      Seen 2026-12-29 1x.
- [ ] `knowledge` **A caller added to anthill.json is refused until the project
      deploys.** `tls.callers` is the deployed manifest's, so a new `ah`
      command calling it answers 403 (ANT-ERR-216, "not among the service's
      tls.callers") until then: `ah tool secret backup` did for
      ant-printing-press, committed but not deployed. Deploy the callee with
      the commit that adds its caller. Seen 2026-12-29 1x.
- [ ] `env` **A worktree sharing `target/` serves its builds to the main tree.**
      Cargo hashes a path crate by its path in the workspace, so a worktree at
      HEAD built with `CARGO_TARGET_DIR` set to the main tree's replaced the
      main tree's `ant-library`, and its newer timestamps made cargo take the
      main tree's older edits as built: "cannot find
      `DEFAULT_REPLICATION_FACTOR`" for a constant that was there. Touching
      the changed files rebuilds them; a worktree builds into its own target.
      Seen 2026-12-29 1x.
- [ ] `env` **Sessions building in the main tree's `target/` break and block
      each other.** Two `cargo test` runs failed mid-build with "extern location
      for quote does not exist" and "for tracing_core does not exist" as another
      session's build replaced those files, and another session's `cargo test`
      held the build lock for 20 minutes, so `ah dev ant-zookeeper`, which builds
      in `target/` (its dev.sh runs `$repository_root/target/...`), waited
      behind it, then rebuilt from cold. Tests run with their own
      `CARGO_TARGET_DIR`; `ah dev` can't. Seen 2026-12-29 3x.
- [ ] `knowledge` **ESC/POS feeds a line with `ESC d 1`, not `\n`.** escpos's
      `writeln` sends text then `ESC d 1`, and status requests are 4 bytes
      (`DLE EOT n 0`), so a receipt's raw bytes don't read as lines.
      ant-printing-press's `ReceiptFile` writes the text it would print.
      Seen 2026-12-29 1x.

- [ ] `env` **Another session's half-finished edit breaks every `ah` build.**
      `ah` rebuilds anthill from the main working tree, and an uncommitted
      `StorageNodes::new` signature change left
      `anthill/src/cmd/tool/ant_archive.rs` calling it with 4 of 5 arguments,
      so `cargo build -p anthill` failed for every session. Building from a
      clean worktree at HEAD works around it, building into its own target
      (see above). Seen 2026-12-29 2x.
- [ ] `knowledge` **`security import` takes no PKCS#8 PEM key.** `-f openssl`
      and `-f pkcs8` both answer "Unknown format in import" for a `BEGIN
      PRIVATE KEY` file; a PKCS#12 of the key and its certificates imports.
      Seen 2026-12-29 1x.
- [ ] `knowledge` **consul-template's `services` gives a service every
      instance's tags.** ant-archive-storage has `typesofants:service` from
      its fleet instance, so filtering by it there still let the storage
      nodes outside the network through: check each instance's own `.Tags`
      inside `service`. Seen 2026-12-29 1x.
- [ ] `env` **No `yq` on the laptop, and no PyYAML.** Tests that need a
      rendered YAML's structure grep its lines instead. Seen 2026-12-29 1x.
- [ ] `knowledge` **`sudo -n` over ssh pages.** ant has no passwordless sudo,
      and the refusal is an error in sudo's log, so a read-only look fired
      host.log.errors{service="sudo"} on antworker001. Read what ant can
      read, or `ah tool logs`. Seen 2026-12-29 1x.

- [ ] `bug` **A database deploy fails its migration step when Postgres is
      slow to come up.** Beta's new ant-archive-db (pipe-4805b17a34d4):
      `deployment_verification` finished at 18:00:00 with the container up but
      initdb still running, and `database_migration` gave up at 18:01:04
      ("connect to 192.168.1.160:3257 ... Connection refused"); Postgres
      accepted connections at 18:01:10. Not only the first deploy: beta's
      ant-data-farm (pipe-c98d28ac8dcf) failed the same at 03:09:26 on
      2026-12-30, while four databases deployed at once. `ah tool deployments
      retry` on the step went on. Seen 2026-12-30 2x.
- [ ] `bug` **`rotate-node-password --env beta` tells you to run
      `derive-node-auth` without `--env`.** Its hint ("send its owner `ah tool
      ant-archive derive-node-auth antworker002`") drops the environment, so
      following it word for word derives prod's node file from prod's
      passwords, not beta's (`projects/anthill/src/cmd/tool/ant_archive.rs`).
      Seen 2026-12-29 1x.
- [ ] `knowledge` **A tmpfs Docker volume is empty to a process on a host.**
      Docker is the snap, whose daemon runs in snap's own mount namespace: a
      volume's tmpfs is mounted at its `_data` only there, and the host sees
      the directory underneath, empty. ant-notary, a host process, crash-looped
      for 20 minutes in prod ("dial unix .../ant-notary-db-socket/_data/
      .s.PGSQL.5432: no such file or directory") while every container test
      passed. A host directory, bind-mounted, is seen by both. Seen 2026-12-28
      1x.

- [ ] `name` **ant-zookeeper's `ANT_ZOOKEEPER_ROOT_PATH` is relative to
      PERSIST_DIR, not the working directory**, and an absolute one replaces
      PERSIST_DIR outright (`PathBuf::join`). Running ant-zookeeper from
      another checkout with it absolute found an empty secrets-db and refused
      every artifact, and minted the laptop's certificate into the wrong
      directory. Seen 2026-12-28 1x.

- [ ] `knowledge` **postgres_exporter refuses a `userpass` auth module
      without a password**, "has no username or password", even when the
      database logs in by certificate. It needs a placeholder password; found
      only by running it against a cert-only Postgres. Seen 2026-12-28 1x.
- [ ] `knowledge` **bb8 opens a replacement as soon as `min_idle` drops.** A
      test that counted `connections_created` around two checkouts passed over
      TCP and failed over a unix socket, where the replacement opens before the
      count. `get_waited == 0` is what says a request never waited.
      Seen 2026-12-28 1x.
- [ ] `env` **`git stash` takes other sessions' uncommitted work along.** I
      stashed to compare a test against HEAD; another session's .gitignore and
      design-doc edits went with it until the pop. Compare with a worktree
      instead. Seen 2026-12-28 1x, 2026-12-30 1x (from a project directory, to
      check prettier; it also swapped files under a background cargo test).
- [ ] `env` **A cargo run piped into `| head` before a second command hid a
      compile error.** `cargo clippy ... | grep | head -40; cargo test ... |
      grep` printed only warnings, so I took the test run for finished; the
      test build had failed on an error `head` cut off. Write cargo's output to
      a file and grep that. Seen 2026-12-28 1x.
- [ ] `knowledge` **ant-archive's fixed-size chunker places chunk N only once
      chunk N+1's bytes arrive.** It reads a chunk ahead to know which is the
      last ("cont" vs "last" AAD), so a test holding an upload open mid-body has
      to send two chunks before the first one's placements exist. Seen
      2026-12-28 1x.
- [ ] `bug` **`sd::service_discovery_resolves_every_instance` fails under
      load** (the full ant-library suite, with Postgres tests beside it) and
      passes alone. Seen 2026-12-28 1x.
- [ ] `knowledge` **mise bootstrap's pgdg source conflicts with libre-notes'
      pgdg.list.** mise writes `mise-pgdg.sources` with Signed-By; next to the
      old `pgdg.list` without it, `apt-get update` fails ("Conflicting values
      set for option Signed-By"), found in an ubuntu:22.04 container. The old
      file has to go `absent` in `phase = "pre-packages"`. Seen 2026-12-28 1x.
- [ ] `data` **`mise bootstrap remote status` prints only counts per kind**,
      even with `--json`, and `remote exec` uploads nothing, so seeing which
      resource drifted takes staging mise and the config in a host's /tmp by
      hand and running `mise bootstrap plan --unprivileged`. Seen 2026-12-28 1x.
- [ ] `knowledge` **`mise bootstrap remote --dry-run` needs sudo.** On the
      first step past packages it stops with "sudo requires a password but no
      TTY is available", since ant's sudo takes a password; it needs
      `--ask-sudo-password` and a person. Seen 2026-12-28 1x.
- [ ] `name` **mise plan says "installed (any version)" for a `"latest"`
      package it will upgrade.** The action is `update`, to apt's candidate
      (postgresql-client-15 15.15 to 15.20). Seen 2026-12-28 1x.
- [ ] `env` **curl to mise.jdx.dev timed out** (exit 56, "Recv failure")
      fetching its schema; `gh api repos/jdx/mise/contents/schema/mise.json`
      got the same file. Seen 2026-12-28 1x.
- [ ] `knowledge` **mise bootstrap installs snaps.** `snap:` packages take
      `channel` and `classic`. Its overview pages list only apt, dnf, pacman
      and Homebrew, so I first told the user snaps weren't supported; the
      schema (`bootstrap.packages`) says otherwise. Seen 2026-12-28 1x.
- [ ] `bug` **Nothing checks a project's `.anthill/run.sh` before it runs on a
      host.** An apostrophe in a `${VAR:?message}` inside double quotes made
      ant-measuring-the-database's run.sh a syntax error (exit 2), found only
      when every host's unit failed and the deployment unwound. `shellcheck`
      and `bash -n` both catch it. Seen 2026-12-28 1x.

- [ ] `knowledge` **`clientcert=verify-ca` refuses `sslmode=prefer` clients.**
      postgresql_embedded's sqlx and libpq's default take TLS without a
      certificate and never fall back to plaintext, so a `hostssl` line that
      requires one refused the test helper's own connection (PoolTimedOut).
      Seen 2026-12-27 1x.
- [ ] `bug` **postgresql_embedded's sqlx (macOS native TLS) is sometimes
      refused by a Postgres whose `ssl_ca_file` is set**, error -9806
      "connection closed via error", in some runs and not others with the
      same code. TestDatabase::serving_tls turns TLS on by reload after the
      database exists. Seen 2026-12-27 3x.
- [ ] `knowledge` **tokio-postgres's `Config::host` adds a host, it doesn't
      replace one.** Setting the address, then the name for TLS, made two
      hosts with one `hostaddr`: "invalid configuration". Seen 2026-12-27 1x.
- [ ] `knowledge` **Postgres won't start with a key file others can read**,
      and the test CA wrote `key.pem` as 0644 ("pg_ctl: could not start
      server", nothing else). It writes 0600 now, as spiffe-helper does. Seen
      2026-12-27 1x.

- [ ] `env` **This laptop's npm 11.3 (Node 24.0.1) rewrites every lockfile
      Dependabot wrote, dropping each native package's `libc` field.** A one-
      package `npm install` was a 270-line diff; `npx npm@latest install` (12,
      which warns about Node 24.0.1) wrote 40 lines. Seen 2026-12-26 1x,
      2026-12-27 2x.

- [ ] `name` **anthill's binary is `anthill`, not `ah`.** `cargo test --bin ah`
      failed "no bin target named `ah`"; `ah` is a wrapper script around it.
      Seen 2026-12-25 1x, 2026-12-26 1x.
- [ ] **`ah` must run from the repository root.** Elsewhere it panicked
      "Malformed or missing .env".
- [ ] **`ah tool logs --limit` stops at 5000.** Loki refuses more, so 20000 is
      an error, not a capped answer.
- [ ] `bug` **A commit on `main` fails `cargo test -p ant-zookeeper` until
      other uncommitted work lands.** At b9d491c6 ant-notary-db's anthill.json
      names `database_secret_name`, which only the uncommitted Docker change's
      anthill-manifest reads, so
      `every_docker_projects_compose_renders_in_beta_and_prod` fails "missing
      field" in a clean worktree, and cargo stops before the integration
      tests. Checking a commit alone takes a worktree; the shared checkout
      always has someone's work in progress. Seen 2026-12-26 1x.
- [ ] `knowledge` **`open(p,'w').write(f(open(p).read()))` empties the file
      before reading it.** Python opens for writing first, so `f` got `""`,
      raised, and left FRICTION.md empty, with other sessions' uncommitted
      lines in it. Read into a variable on its own line first. It came back
      from `~/.claude/file-history/<session>/` plus the later writes replayed
      from the sessions' transcripts (2026-12-26).
- [ ] **zsh's `echo` turns `\t` into a tab.** Use `printf` to pass text with
      backslashes.
- [ ] `env` **zsh expands an unquoted `--include=*.md`.** `grep -r ...
      --include=*.md` or `*.tsx` fails "no matches found" before grep runs;
      quote it, `--include='*.md'`. Seen 2026-12-26 5x, 2026-12-28 4x
      (`*.rs`, an unquoted `build/tmp.project.build/*/` that matched
      nothing, and `ls .github/workflows/*` when the directory is absent),
      2026-12-30 6x (`*.json`, `*.rs`, `dashboards/*.json`, `tsconfig*.json`).
- [ ] `knowledge` **macOS sed has no `\b`.** A `s/word\b/.../` silently
      matches nothing there; use Python or perl for word-boundary renames. Seen
      2026-12-26 2x: a `ConsulKv` rename did nothing.
- [ ] `knowledge` **OpenSSL 4's `-not_before` takes no `now`.** It wants `today`
      or `[CC]YYMMDDHHMMSSZ`; `-not_after` alone is enough for a short-lived
      test CA. Seen 2026-12-26 1x.
- [ ] `knowledge` **A spire-agent's own SPIFFE ID isn't the join token's
      `-spiffeID`.** It's `spire/agent/join_token/<token>`; the token's ID is an
      alias entry parented on it. Seen 2026-12-26 1x.
- [ ] `env` **No unix socket on a macOS directory mounted into Docker.**
      spire-server with its `socket_path` under a bind-mounted `PERSIST_DIR`
      logged "Starting Server APIs", then stopped them in the same second with
      no error at info, and stayed running, serving nothing. A Docker volume
      works. Seen 2026-12-26 1x.
- [ ] `env` **Docker's published port listens before the program does.** `ah
      dev` waits for a dependency's port, which Docker opens at once: ant-notary
      started during ant-notary-db's first start, and spire-server got "EOF".
      Seen 2026-12-26 3x.
- [ ] `knowledge` **A new SPIRE entry takes a few seconds to reach the agent.**
      `spire-agent api fetch x509` right after `entry create` said "no identity
      issued"; it worked 5 seconds later. Seen 2026-12-26 1x.
- [ ] **Timing a TCP connect from bash measures bash.** Forking `date` around
      the connect read 25ms; Python measured the same connect at 1.65ms.
- [ ] **`probe.sh` runs with `set -u`.** A `local x` left unset fails the whole
      probe on every host at its first read ("unbound variable"); my smoke test
      skipped the CPU test and missed it.
- [ ] **`ssh antworker001` doesn't resolve.** Hosts are
      `antworker001.hosts.typesofants.org`; the short name works only in `ah`.
      Seen 2026-12-27 1x, 2026-12-30 1x, 2026-12-31 1x.
- [ ] **Next's standalone server drops idle connections after 5s.** Node's
      default `keepAliveTimeout`, unless `KEEP_ALIVE_TIMEOUT` is set, while the
      gateway's upstream pool kept them for nginx's default 60s.
- [ ] **`ah deploy a b c` says "one after another" but its deployments
      overlap.** Deploying ant-gateway with ant-on-the-web failed
      ant-on-the-web's `route_proxy_update`: the gateway container was
      restarting for its own deployment (`nginx -t ... is not running`).
      `ah tool deployments retry` on the failed node finished it.
- [ ] **Prepared statements made `get_released` slower.** Its
      `$2::int is null or ...` gets a generic plan once cached, worse than the
      re-planned query. "Prepare everything" isn't free here.
- [ ] `knowledge` **`git grep x -- 'projects/*/src'` finds nothing.** A
      pathspec glob matches the path itself, not files under it, so it printed
      no matches though `metrics!` is used in two projects' src. Use
      `'projects/*/src/**'`, or `grep -rn --include='*.rs'`. Seen 2026-12-26
      1x, 2026-12-28 1x (`'projects/*/tests/**/*.rs'` counted 79 integration
      tests, not ~600); `\b` in `git grep -E` matched nothing too, use `-w`.
- [ ] **The shell's `grep` is ugrep, which refuses big repeats.** A pattern
      like `[^"]{0,250}` fails with "exceeds complexity limits"; read the
      transcript with Python instead.
- [ ] **Two `npm run test:e2e` runs in one checkout break each other.** Each
      rebuilds `.next/standalone`, so another session's build deletes it under
      a running test ("no standalone build"). Check `ps` for a `next build` in
      the same project first.
- [ ] `env` **zsh reads `$c:services.json` as `$c` with the `:s` modifier.**
      `git cat-file -p $c:services.json` in a loop got only the commit hash,
      so `git show` printed the whole commit and json.load/jq failed on every
      revision; it looked like git or Python was broken. Write `${c}:path`.
      Seen 2026-12-28 6x.
- [ ] `knowledge` **`git log -S'"x"' -- services.json` doesn't find a move.**
      -S finds changes in how many times the string occurs, so moving
      ant-sawmill from antworker005 to 004 (de095ff2) didn't show; comparing
      each revision's placement with jq did. Seen 2026-12-28 1x.
- [ ] **Sessions share one git index.** Another session's staged files sit in
      it, so a plain `git commit` takes them along. Commit only your files from
      a private index: `GIT_INDEX_FILE=<tmp> git read-tree HEAD`, `update-index
      --cacheinfo`, `write-tree`, `commit-tree`, `update-ref main <new> <old>`.
      Seen 2026-12-29 1x.
- [ ] **zsh doesn't split `$F`.** `F="a b"; git checkout -- $F` passes one
      path "a b". Write the paths out or use an array.
- [ ] **`ah tool` needs to run inside the repository.** From the scratchpad it
      fails with "failed to find git root". Seen 2026-12-28 2x.
- [ ] **`ah tool ant-monitor read` matches the exact title.** The dashboard is
      `ops`, not `Ops`.
- [ ] **Turbopack refuses a symlinked `node_modules`.** A copy of a Next
      project to build elsewhere needs `cp -cR` (APFS clone) of it instead.
- [ ] `env` **`ah tool metrics query 'time() - node_boot_time_seconds'` ran
      past the 120s Bash timeout** and went to the background; with a second
      `changes(node_boot_time_seconds[90d])` query it took several minutes to
      answer (2026-12-26). ssh to each host was faster.
- [ ] `bug` **An ssh loop over the hosts hung on antworker003 past
      `timeout 20`.** `timeout` didn't end it; ssh with
      `-o ServerAliveInterval=5 -o ServerAliveCountMax=2`, run per host in
      parallel, answered in seconds (2026-12-26).
- [ ] `env` **`ah` hangs without a word while another cargo holds the build
      lock.** `bin/ah` runs `cargo build --quiet` first and hides its output, so
      with rust-analyzer's `cargo check` and a `cargo test` running, `ah tool
      metrics query` printed nothing for minutes; `target/debug/anthill` ran at
      once. Seen 2026-12-26 3x (`ah tool ant-monitor list` ran past 120s; `ah tool
      logs` behind a `cargo test`).
- [ ] `name` **`ah tool deployments show` takes a pipe id, not the deployment's
      id.** `list` prints `828-2026-12-26-6-35-a2895b54`, and `show` with it says
      "isn't a service in services.json"; the pipe ids (`pipe-...`) only show
      after `show <service>`. Seen 2026-12-26 1x.
- [ ] **ant-zookeeper's 400 for an artifact names no field.** `ah deploy
      ant-notary-db` got "Project configuration file 'anthill.json' was
      malformed." for `database_secret_user` where the postgres archetype reads
      `username_secret_name`; serde's error, which names it, isn't in the
      answer. Seen 2026-12-26 1x.
- [ ] **A slow artifact_replication runs again beside itself.** Uploading
      ant-notary-db's 273 MB to antworker004 stopped the job's heartbeat past
      60s, so release_stale_nodes (ANT-ERR-080) made the node executable and
      started it again while the first upload went on: four runs, two installs
      of 889 (`889-...1`, `889-...2`), and the runs' results landing on jobs no
      longer theirs (ANT-ERR-071, 072). ant-host-agent's eviction then removed
      `.1` and the docker image tag `.2` runs, so the unit couldn't start; that
      eviction is fixed, the duplicate runs aren't. Seen 2026-12-26 1x.

- [ ] `knowledge` **A new ant-data-farm migration reaches prod only with
      `ah deploy ant-data-farm`.** `connect_discovered` takes migration dirs,
      but ant-on-the-web passes none; the `database_migration` step of the
      postgres archetype's pipeline applies them. I told the user deploying
      ant-on-the-web would migrate. Seen 2026-12-30 1x.

## Running the stack safely

- [ ] `knowledge` **`kill -INT <pid>` of `ah dev` leaves the database
      running.** dev.sh's `docker-compose up` outlives it. `kill -INT -<pid>`,
      as `ah dev` prints it, works only when `ah dev` leads its process group,
      as from a terminal; started from another shell, signal the compose
      process too. Seen 2026-12-31 2x.

- [ ] `bug` **ant-monitor restarted three times during ant-host-agent's
      deploy** on 2026-12-30 from 02:55:39: consul-template exited 0 once,
      then 255 twice with "child process exited with code -1", and systemd
      restarted it. Each start replays the WAL for 45s, so Prometheus was
      unready about 2 minutes. No OOM in antworker005's logs, and its
      ant-host-agent was not deploying at 02:55:39. Cause unknown. Again at
      18:39:25 and 18:40:36 during ant-measuring-the-database's deploy:
      Prometheus logged "Received an OS signal, exiting gracefully...
      signal=terminated" before consul-template's "child process exited with
      code -1", so something signals Prometheus itself, not consul-template;
      ant-host-agent sends no signals. The second start discarded an out of
      sequence mmapped chunk file. Seen 2026-12-30 3x.
- [ ] `knowledge` **`ah tool logs ant-monitor` reads `role="prod"`**, but a
      global_infrastructure project's lines are `role="infra"`: it answers
      "No lines". `ant-monitor:infra` works. The mTLS design says `ah` reads
      the role from the manifest; logs.rs takes it from `:<env>` only.
      Seen 2026-12-31 3x (ant-host-agent).
- [ ] `bug` **Moving ant-monitor to global_infrastructure took Prometheus
      down for 7 minutes.** ant-zookeeper put its alerts under
      `alerts/infra/ant-monitor` and left `alerts/prod/ant-monitor`, so the
      rendered rules had each group twice, and Prometheus exits on that
      (status 2). The deploy's verification had passed 16s before it exited.
      ant-zookeeper now removes the other role's key. Seen 2026-12-29 1x.
- [ ] `bug` **Stopping `ah dev ant-zookeeper` stops the dev Consul it
      started, and a new one started right after finds it still shutting
      down**: "ant-matchmaker is already running outside of ah dev", then
      every lookup refused and ant-zookeeper exited "service not found:
      ant-zookeeper-db". Starting it once more worked. Seen 2026-12-29 1x.
- [ ] `knowledge` **pgautoupgrade's pg_upgrade logs in as `POSTGRES_USER`**
      (default `postgres`), so a data directory whose owner has another name
      fails mid-upgrade ("role postgres does not exist") with its files moved
      into `old/` and a half-made `new/`. ant-base-db's entrypoint renames the
      owner first, with the data's own version's binary. Seen 2026-12-28 1x.
- [ ] `bug` **Postgres's single-user mode doesn't take the CMD's settings**, and
      a database with a logical replication slot refuses to start below
      `wal_level=logical`. ant-base-db's entrypoint renamed in single-user mode
      without them, so ant-notary-db crash-looped from 03:12 on 2026-12-29 and
      ant-notary with it. The silo, which has no slot of its own, passed first,
      and the test's database had no slot. The entrypoint passes the CMD's
      settings now; the test has a slot. ant-notary stayed down after its
      database came back: service units restart after systemd's default 100ms,
      so five tries in under a second spend the start limit, and only a deploy
      started it again. Seen 2026-12-29 1x.
- [ ] `knowledge` **ant-host-agent registers every active service again when it
      starts**, from each one's installed anthill.json, not only the one being
      deployed. I assumed the opposite, so dropping `monitoring_database` from
      its registrations took every database's Prometheus probe target away at
      its deploy, before ant-monitor's, and fired `scrape.target_down`. A meta
      change ships with its readers first. Seen 2026-12-29 1x.
- [ ] `knowledge` **The laptop's ant-zookeeper checks manifests by the rules it
      was built with.** After the manifest rules changed, ant-data-silo's
      artifact_replication failed "malformed anthill manifest" until `ah dev
      ant-zookeeper` was started again on the new code, then `ah tool
      deployments retry` went on. Seen 2026-12-29 1x.
- [ ] `knowledge` **Turbopack warns "Dynamic filesystem access causes tracing
      of the whole project" for a file read from an env var's directory.**
      `/*turbopackIgnore: true*/` inside `readFile(...)` still flagged a
      `path.join` in the argument; a template string `${dir}/${file}` after
      the comment built clean. Seen 2026-12-29 1x.
- [ ] `knowledge` **Old ant-host-agents check new manifests by their old
      rules.** A database deploy whose anthill.json dropped the
      `<prefix>_db/_user/_password` secrets failed beta's host_deployment
      "malformed anthill manifest" and unwound. Deploy ant-host-agent first
      whenever the manifest's rules change. Seen 2026-12-28 1x.
- [ ] `env` **Recreating a dev database's container by hand ends `ah dev`'s
      registration.** `docker-compose up --force-recreate ant-zookeeper-db`
      stopped the `ah dev ant-zookeeper-db` process that registered it in dev
      Consul, and ant-zookeeper then exited "service not found". Let `ah dev
      <client>` start it. Seen 2026-12-28 1x.
- [ ] `env` **`migrate.sh` needs `psql` on PATH, which this laptop's shell
      lacks**: it ran with `PATH="$HOME/.theseus/postgresql/17.5.0/bin:$PATH"`,
      or `/opt/homebrew/opt/libpq/bin`. Seen 2026-12-29 2x.
- [ ] `bug` **A command substitution that fails under `set -e` ends the
      script.** ant-base-db's entrypoint's `$(cat "$PGDATA/PG_VERSION")`
      stopped a fresh volume's first start before init; its Docker test
      caught it. Seen 2026-12-28 1x.
- [ ] **The root replacement's last deploy failed on the laptop's stale
      roots.** (`knowledge`) ant-zookeeper's and `ah curl`'s certificates
      were minted before `add-root`, so their `roots.pem` held only the old
      root, and once the hosts moved to the new one ant-zookeeper refused
      antworker004 (`invalid peer certificate: UnknownIssuer`, at
      `artifact_replication`). The runbook said laptops "mint again within 2
      days", true but too late: they must trust the new root before hosts
      serve under it. Now `ah tool notary mint-laptop`, twice in the runbook.
      Seen 2026-12-27 1x.
- [ ] **`revoke-root` checks secrets-db's `notary_roots`, not antworker004's.**
      (`bug`) After `drop-root` and a failed deploy, it would revoke a root
      antworker004 still holds, which comes back at the next intermediate.
      Seen 2026-12-27 1x.
- [ ] **A `pgrep -f` wait loop matched itself.** (`knowledge`) `while pgrep
      -f "scratchpad/wt"` found its own shell, whose command line holds the
      pattern, and `pgrep -x cargo` found another session's builds. Wait on a
      background task's notification instead. Seen 2026-12-27 2x.
- [ ] **A foreground `ah dev`'s recorded pid isn't a process group.** (`bug`)
      `kill -INT -<pid>` from `dev-fs/processes/ant-looking-pretty.json` failed
      with "no such process" while the site listened; only stopping the shell
      that ran it worked, and that left the `.json` behind. Its dependencies'
      pids were groups and stopped cleanly. Seen 2026-12-27 1x. #3360.

- [ ] **`ah dev` gives up on a dependency still compiling.** (`env`) `ah dev
      ant-looking-pretty` waited 15 minutes for ant-on-the-web on port 3231 and
      exited 1 while cargo was still on a cold build; the dependency kept
      building in its own process group, so running `ah dev` again once it
      listened worked. Seen 2026-12-27 2x (also #3165).

- [ ] `knowledge` **Projects that need each other are still separate
      projects.** I wrote one test running ant-notary, ant-notary-db and
      ant-notary-agent together, because none runs without the next. Each
      project stands alone: its own `tests/run.sh` tests only itself, it
      declares what it needs in anthill.json's `dependencies`, and running them
      together is `ah dev <project>`, which starts those first. Nothing in
      CLAUDE.md says a test never spans projects; it only says how `ah dev`
      starts dependencies. Seen 2026-12-26 1x.

- [ ] **Dev and prod zookeeper share one database.** `secrets/dev/build.cfg`
      and `dev-fs/dev-fs/envs/prod.build.cfg` both point at `localhost:3234`,
      the container that holds the real deployment state. There is no dev
      database, so `ah dev ant-zookeeper` acts on real pipelines.
      Want: a separate dev database (own container, port and data directory).
- [ ] **A local backend can deploy to real hosts.** The dev backend loads the
      real `services.json`, short host IDs like `antworker001` resolve on the
      laptop, and ant-host-agent answers on 3232. Anything pending would be
      replicated and deployed for real.
      Want: dev mode uses a dev `services.json` with fake hosts, or a dry-run
      host agent client.
- [ ] **The tick can't be turned off.** `main.rs` always POSTs
      `/deployment/iteration` every 2 seconds. Looking at a UI with seeded
      in-progress states needed database triggers that make the legacy engine's
      writes fail.
      Want: an env flag such as `ANT_ZOOKEEPER_TICK=off`.
- [ ] **`ah dev` can't take env overrides.** Values from `build.cfg` replace the
      parent environment, so pointing the backend at another database port meant
      bypassing `ah` and running the binary with the config sourced by hand.
      Want: process env wins over `build.cfg`, or `ah dev --env KEY=VAL`.

## Getting data to look at

- [ ] `env` **A PromQL range inside single quotes keeps a shell `$(( ))`
      literal.** A polling loop's `'...[$(( i + 2 ))m]'` sent an invalid query
      every minute, and counting matching lines read that as "no PUTs yet", so
      it would have waited 55 minutes for nothing. Build the query in double
      quotes and run it once by hand before looping. Seen 2026-12-29 1x.
- [ ] **`bug` A service's temporary table failed on the silo's event trigger.**
      `ant_data_silo_publish` ran `alter publication` after every `CREATE TABLE
      AS`, as whoever issued it, so ant-archive's vacuum failed every run with
      "must be owner of publication ant_data_silo" once it logged in as
      `service.ant-archive.prod`. Nobody noticed for 6 hours: ANT-ERR-149 is an
      error log line without an alert. `ah tool logs` cuts an error at its
      first line, so the cause ("Caused by: ... owner of publication") shows
      only by reading the exact second with `--from`/`--to`. Seen 2026-12-29
      1x.
- [ ] **`env` Another session's anthill.json edits broke `ah tool db query`.**
      `ah` reads the working tree's anthill.json files at every run, so a
      manifest change one session makes (dropping `ant_data_silo_db`) fails
      every other session's `ah` with "malformed anthill manifest" until
      `cargo build -p anthill` compiles again. Seen 2026-12-29 1x.
- [ ] **`name` ant-archive's `instance_id` is `archive_job.lease_holder`.**
      The state field naming an instance is `instance_id`, and the vacuum
      lease's column holding it is `lease_holder`, so a query for
      `instance_id` fails. `ah tool db schema <table>` before a query. Seen
      2026-12-29 1x.
- [ ] **`knowledge` `git diff services.json` lines unrelated rows up.** Moving
      one project and adding two others to a host's list showed as
      `ant-archive` -> `ant-on-the-web` and `ant-archive-fe` ->
      `ant-looking-pretty`, which reads as a replacement. A per-host `jq` over
      HEAD and the working tree tells what moved. Seen 2026-12-29 1x.

- [ ] `data` **`ah tool logs` says "No lines" for every service when Loki's
      reads reach an instance holding nothing.** On 2026-12-28 ant-sawmill ran
      on antworker004 (services.json, 0 streams, the one queries reached) and
      antworker005 (129 streams, the one Vector writes to). "No lines" read
      like a quiet service, not a broken read; only
      `loki_ingester_memory_streams` per instance told them apart. Seen
      2026-12-28 2x (`loki_distributor_lines_received_total` per instance
      the second time).

- [ ] **The silo's mirror shows NULL for a column added to rows that existed before.**
      `ant_archive_db.archive_client.capability_can_read_all_metadata` is
      empty for c-8f6df5187ad0 and client-typesofants, though migration 013
      made it `not null default false`. An `add column ... default` changes no
      rows, so nothing streams to the mirror, which reads as "unknown" where
      prod says false. Only rows written since carry it. (data)

- [ ] **No throwaway database command.** Making an isolated database meant
      `docker inspect` on the real container to find its image, env vars and
      secret mounts, then rebuilding them by hand in `docker run`.
      Want: `ah dev ant-zookeeper-db --ephemeral --port N`.
- [ ] **No seed data for UI states.** Showing in-progress, failed and finished
      states meant reading engine internals: the byte-exact serde JSON of
      events. Then hand-written SQL.
      Want: a demo seed (`ah seed ant-zookeeper --demo`) covering every state.
- [ ] **No quick `psql`.** Queries went through
      `docker exec … psql`. Seen 2026-12-25 1x: `docker exec ant-data-farm
      psql` without `-U` fails `role "root" does not exist`; every database's
      owner is `postgres` and its database `typesofants`.
      Want: `ah psql ant-zookeeper-db [--ephemeral]`.
- [ ] **No list endpoint for the new engine.** There is no `GET /projects`.
      Seeing every project meant looping over `services.json` and calling
      `GET /projects/{id}` for each.
- [ ] `data` **"The website is down" was down only for logged-in visitors.**
      curl and a fresh headless Chrome got v1.825's normal page with a 200;
      the error page showed only with a `typesofants_auth` cookie, and the
      cause was in `ah tool logs ant-looking-pretty --level error` (ANT-ERR-175).
      Check the logs before concluding a page is fine from a logged-out view.
- [ ] `bug` **ant-looking-pretty deployed to prod ahead of the ant-on-the-web
      it needs.** 827's frontend reads `primaryContact` from `GET /user`;
      prod's backend was still 825, so its zod schema refused every logged-in
      render (2026-12-26 06:19). Nothing orders a frontend's deploy after the
      backend it depends on.
- [ ] `bug` **Nothing runs ant-looking-pretty's `npm run test:integration`
      before a deploy.** Its fake ant-on-the-web's logged-in user had no
      `primaryContact` since 83f804f, so the profile test rendered a 500, the
      same schema refusal as the 2026-12-26 outage, and nobody saw it.
- [ ] `env` **`ah tool logs` over 2h, `ah tool deployments show` and `ah tool
      metrics query` ran past 60-120s Bash timeouts** and went to the
      background, mid-outage; a 7-day `metrics query` never came back in 100s.
      Seen 2026-12-26 5x.
- [ ] `knowledge` **A host's boot time disagrees with itself.** On antworker007,
      `who -b` said 05:16, `uptime -s` 05:33 and `journalctl --list-boots`
      19:53 for the same boot on 2026-12-25, and `last -x reboot` shows every
      boot "still running". The clock is set after boot, so wtmp and the journal
      record different moments; `uptime -s` (or `node_boot_time_seconds`) is the
      one to read.
- [ ] `name` **The kernel package's name doesn't say how old it is.**
      `linux-image-lc-lts-arm64` reads like a maintained LTS track, but Libre
      Computer's repo has published nothing on it since 6.1.54 (2023-09-22),
      and its "stable" track is older still, 6.1.26. `apt list --upgradable`
      never lists it, so the hosts look up to date.
- [ ] `knowledge` **An alert shorter than the step is missing from `ALERTS
      --since 1d --changes`.** At the default ~12m step the 5m-long
      ant-on-the-web.http.errors firing didn't show at all; `--step 1m` found it.
      Nor does `--changes` print when a series ends, so it can't say what is
      still firing: the last sample of each over `--since 25m --step 1m` can.
      Seen 2026-12-29 2x.
- [ ] `knowledge` **anthill.json's `dependencies` order only `ah dev`.**
      ant-on-the-web lists ant-data-farm, but ant-zookeeper runs each service's
      pipeline on its own, so ant-on-the-web reached prod 10 minutes before the
      migration its code needed (2026-12-26 06:45 vs 06:55 UTC). Seen 2026-12-26
      1x.

- [ ] `knowledge` **An ant-on-the-web integration test that gets a 500 shows no
      server error.** The log only reaches the output with
      `#[tracing_test::traced_test]` on the test, added and removed again to
      read one `ANT-ERR-056`. Seen 2026-12-30 2x.

## Seeing the page

- [ ] `knowledge` **eslint's `react-hooks/purity` refuses `Date.now()` in a
      Server Component too,** even an async page that renders per request.
      ant-zookeeper-fe's home page reads the clock in `listDeployments` instead,
      as the moment the data was read. Seen 2026-12-30 1x.
- [ ] `knowledge` **ant-zookeeper isn't in prod's Consul, so `ah curl
      ant-zookeeper:prod/...` fails.** Its API answers on localhost:3235 in dev.
      Seen 2026-12-30 1x.

- [ ] `knowledge` **react-tooltip 6 measures a tooltip's first show before it
      applies the `border` prop,** so the first show sits 2px lower than later
      ones, and a synthetic mouseover sometimes never opens it while `isOpen` and
      the DevTools hover do. Measuring only `isOpen` probes hid it. Seen
      2026-12-26 1x.

- [ ] **No browser an agent can drive.** Only the Chrome CLI
      (`--headless --screenshot`, `--dump-dom`): no clicking or navigation, a
      fixed viewport, and cropping with `sips` after guessing pixel offsets from
      a downscaled image.
      Want: a checked-in Playwright script, such as
      `ah screenshot <url> [--selector css] [--click css]`, or the built-in
      browser.
- [ ] **The first render showed stale data.** Next's fetch cache
      (`revalidate: 2`, stale-while-revalidate) served data from an earlier
      session: a pipeline ID and revisions present in neither database. Every
      capture had to be taken twice.
      Want: `cache: "no-store"` in dev, or `dev.sh` clears
      `.next/dev/cache/fetch-cache`.
- [ ] **The frontend hardcodes `http://localhost:3235`.** It can't point at a
      backend on another port, so the throwaway backend had to take 3235.
      Want: an env var for the API base URL.
- [ ] **No browser test ever sees a scrollbar.** Playwright launches headless
      Chromium with `--hide-scrollbars`, so a scrolling page is as wide as one
      that doesn't scroll. Removing the flag wasn't enough on the laptop:
      macOS's headless Chrome draws overlay scrollbars, the trackpad kind that
      take no width, and the first measurement had the title in one place on
      every page. A page takes a scrollbar's width only with the flag removed
      and either `::-webkit-scrollbar` styled (any OS) or
      `-AppleShowScrollBars Always` after Chrome's arguments, through a
      wrapper script, since Playwright refuses an argument without a dash.
- [ ] **`node tests/e2e/site.ts` serves whatever `.next/standalone` holds.**
      Only `npm run test:e2e` rebuilds it first; run alone, it served a build
      older than the last change to `src`.
- [ ] **`clientWidth` doesn't count the space `scrollbar-gutter: stable`
      keeps.** With `stable` on `<html>`, `<body>`'s `overflow-x: hidden` and
      a page that doesn't scroll, `document.documentElement.clientWidth`
      read the whole window (400) while the footer stopped at 385. Measure the
      kept space from an element's box, not from `clientWidth`.
- [ ] `env` **ant-looking-pretty's e2e fails tests while cargo compiles.** With
      a workspace `cargo check` running, the suite took 15.6m and 5 of 214
      tests didn't pass; alone it took 16s and all passed (2026-12-26). Don't
      run it next to a Rust build.

## Finding things

- [ ] `knowledge` **"Is this instance on my host" is an address check.** An
      instance's address against this host's interfaces (`os.networkInterfaces()`,
      `if_addrs`); in tests 127.0.0.1 is the host's and 10.0.0.x others'. I
      first compared Consul node names and registered "other host" instances
      through the catalog, which the user rejected as needless. Seen 2026-12-28
      1x.
- [ ] `bug` **A project moved in services.json keeps running where it was.**
      Nothing deactivates the old host's instance; docs/moving-a-project.md
      does it by hand. It stays passing in Consul, so service discovery mixes
      it with the new one, while the gateway's route follows only the last
      deploy's hosts. ant-sawmill moved 005 -> 004 in de095ff2 and both ran:
      ant-lumberjack's sink.yaml.ctmpl silently kept the last passing
      ant-sawmill (005) and the gateway sent `ah tool logs` to 004, empty, from
      deploy 893 (2026-12-27) until it moved back on 2026-12-28. Seen
      2026-12-26 1x, 2026-12-28 1x.
- [ ] `knowledge` **"Deployed" in an old session didn't mean where
      services.json said.** de095ff2's session put ant-sawmill on 004 and
      reported it deployed; it ran on 005, likely because ant-zookeeper then
      read services.json only at startup (re-read per request since
      0857aa1d). Check the host with `ah tool cluster services <project>`.
      Seen 2026-12-28 1x.

- [ ] **I wrongly concluded `ah dev ant-zookeeper-fe` didn't work.** My search
      didn't include `.anthill/dev.sh`, and nothing lists which projects `ah dev`
      supports.
      Want: `ah dev --list`, or a table in `docs/developer-guide.md`.
- [ ] **The test baseline was red.** 2 unit and 14 integration tests in
      ant-zookeeper failed before any change, so the suite couldn't show whether
      a change broke something.
      Want: CI running `cargo test -p ant-zookeeper` on `main`.
- [ ] `env` **`cargo test --workspace --lib` fails 13 ant-zookeeper tests.**
      They panic at `pg.start()` in `ant-library-test/src/db.rs`, with every
      crate's embedded Postgres starting at once; `cargo test -p ant-zookeeper
      --lib` alone passes all 117 (2026-12-26). Test it per package. Seen
      2026-12-26 again: `cargo test -p ant-zookeeper --test '*'` alone failed
      27 at the same `pg.start()`, and passed all 93 with `--test-threads=4`.
- [ ] `knowledge` **Dependabot PRs merged one after another can leave
      Cargo.lock unresolvable.** Each was made against the old lock, and git
      merges their hunks without conflict, so tower-http's and rs-consul's
      entries kept naming rustls, http and http-body versions the minor group
      had just replaced; `cargo check --locked` on main refused the lock
      (2026-12-26). Run it after each batch of merges.
- [ ] `knowledge` **`git add <my files> && git commit` also commits what another
      session already staged.** The checkout is shared, and 62c10088 took
      another session's staged deletion of ant-on-the-web's `routes/metrics.rs`
      with it, so main didn't compile until the next commit put it back
      (2026-12-26). Run `git diff --cached --name-only` before committing, or
      `git commit -- <paths>`. Seen 2026-12-26 2x: the staged deletion was
      my `git rm`; delete with plain `rm` in the shared checkout. Seen
      2026-12-27 1x: `git rm` again, unstaged before anything was committed.
- [ ] `knowledge` **`cargo check ... | grep error; echo EXIT ${PIPESTATUS[0]}`
      read as a pass while ant-host-agent didn't compile.** Short-format
      errors start with the file path, not `error`, and a backgrounded or
      timed-out run printed nothing at all. Write cargo's output to a file,
      `echo $?` straight after, then grep the file (2026-12-27).
- [ ] `knowledge` **A Dependabot alert's "fixed in" and the lock's version
      don't say whether it applies.** Its `first_patched_version` is one
      range's: `time`'s said 0.2.23 while the lock held 0.1.45, whose line has
      no fix. And rustls and rustls-webpki alerts stayed open with 0.23.49 and
      0.103.17 locked, because async-stripe kept rustls 0.21 and webpki 0.101
      beside them. Read the alert's `vulnerable_version_range`, then `cargo tree
      -i <crate>@<version>` for each copy in Cargo.lock (2026-12-27).
- [ ] `data` **A Dependabot PR's only check is GitGuardian.** Its green check
      says nothing about whether the bump builds: nodemailer 10, rsa 0.10 and
      tower_governor 0.8 were green and don't compile. Each had to be checked
      out and built by hand (2026-12-26).
      Want: CI building and testing the projects a PR touches.
- [ ] **Secrets live inside the repo tree.** `secrets/` and `dev-fs/…/secrets-db`
      sit next to code, so agent tooling refuses or asks before broad listings
      or greps. That slows down even safe reads like "which `build.cfg` sets
      this port".
      Want: secrets outside the working tree, or configs that hold no secrets
      in their own directory.

## Noise

- [ ] `bug` **ant-lumberjack's counters vanish 5 minutes after their last
      increment.** Vector's prometheus_exporter stamps each sample with the
      last event's time (`time() - timestamp(...)` is minutes while the scrape
      is seconds), so Prometheus's 5m lookback drops the series until the next
      line. `{service}.log.errors` then reads the reappearing series as new and
      counts its whole total: ant-sawmill's "20 errors" were 17 new and 3 from
      hours before. Want: `suppress_timestamp: true` on the metrics sink. Seen
      2026-12-29 1x.
- [ ] `knowledge` **ant-sawmill logs errors for every log query that hits its
      limit.** The frontend cancels the remaining split sub-queries, and the
      queriers log `error notifying scheduler about finished query` EOF,
      `context canceled` and `closing iterator`, all at level=error, while the
      query answers 200. `ant-sawmill.log.errors` fired 2026-12-29 17:57 on
      three 48h `ah tool logs` filter queries that returned 40 of 40 lines. Seen
      2026-12-29 1x.
- [ ] `knowledge` **`host.log.errors` for `user@1001` is an SSH login.** Each
      login as `ant` that starts its systemd user manager starts PipeWire, whose
      pw.conf logs `execvp error 'pactl': No such file or directory` at error.
      Every user@1001 error on every host in 7 days was that line. Seen
      2026-12-29 1x (antworker004).

- [ ] **Consul health errors every tick.** With no local ant-matchmaker, the dev
      backend logs `ANT-ERR-045` and `ANT-ERR-046` continuously, which buries
      real errors when grepping.
      Want: `ah dev` starts the matchmaker, or the dev backend skips service
      registration when it's absent.
- [ ] **A build's version names a commit it isn't.** `767-2026-12-23-17-15-f4792b6e`
      held slabinfo and ant-lumberjack's PRIORITY change, uncommitted then and
      later committed as d20b792: `ah build` builds the working tree and labels
      it with HEAD. I first read the deployment as running the old code.
      Want: the version marks a dirty tree, or `ah build` refuses one. Seen
      2026-12-26 1x: other sessions' ant-host-agent edits were uncommitted, so
      the logging fix deployed from a `git worktree` of its commit.
- [ ] **Every deployment to antworker008/009 "fails".** They're in services.json
      but not on the tailnet or in Consul, so each pipeline ends `failed` on their
      artifact_replication with "Network is unreachable", even when every live
      host finished.
- [ ] **"vmap_area" in /proc/slabinfo may not be vmap_area.** SLUB merges caches
      of one size and flags and names the line after the first, so antworker003's
      561 MB "vmap_area" isn't in /proc/vmallocinfo, which lists ~1000 mappings.
      /sys/kernel/slab/vmap_area links to the merged cache's directory, as do
      the other names sharing it.
- [ ] **ah system probe is for what a host can do, not what it's doing.** I
      first put merged cache names and a sample of allocations in it. Seen
      2026-12-27 1x: I counted it as host setup when weighing mise bootstrap;
      it isn't setup, every host needs it either way.
- [ ] `name` **Only `ah system apply-boot-unit` sets up hosts.** `ah tool
      secret` handles local secrets and `ah tool notary` handles mTLS and the
      CA, even though docs/libre-notes.md runs both while bootstrapping. I first
      listed all three as host-setup tooling that mise bootstrap would overlap.
      Seen 2026-12-27 1x.
- [ ] **tp_btf refuses a tracepoint's void * argument.** kmem_cache_alloc's
      `const void *ptr` failed the verifier ("arg1 type UNKNOWN is not a
      struct"); raw_tp reads every argument as a u64 instead.
- [ ] **Docker's kernel doesn't vmalloc for a new process.** 6.9+ reuses small
      vmap areas from per-node pools, so 200 processes allocated no vmap_area on
      6.11 though they would on 6.1. A vmalloc over a MiB, like a BPF map's, does.
- [ ] **make deleted the libbpf headers after building.** Outputs of a pattern
      rule only used as prerequisites are intermediate, removed at the end, so
      the next compile outside make couldn't find them: .PRECIOUS keeps them.
- [ ] **pswpout doesn't count zswap's stores.** On 6.1 a page zswap keeps never
      reaches the swap device, so node_vmstat_pswpout read ~1.3k pages in 6h on
      antworker006 while its eBPF counted ~94k zswap stores an hour. zswpout and
      zswpin are what count those, outside node_exporter's default vmstat fields.
- [ ] **Allocations minus frees outran /proc/slabinfo.** The eBPF's allocations
      less frees grew antworker006's merged "vmap_area" cache by ~115k objects
      an hour while slabinfo grew by ~44k, so some frees weren't counted; I had
      dropped the kfree hook a commit earlier, sure that zswap, z3fold and
      vmalloc all free with kmem_cache_free.
- [ ] **Frames in the kstack label have no offsets.** I matched
      `zswap_free_entry\+` and got nothing: the decoder writes bare names joined
      by newlines.
- [ ] **increase() over a window holding an exporter's restart drops counts.**
      Twice I compared eBPF allocations less frees with slabinfo, and with
      zswap's stored pages, over a window that began before the exporter
      restarted on deploy, and read the gap as uncounted frees. Two readings
      on the host, 120s apart, matched exactly: 234 entries allocated, 56
      freed, 178 more pages stored.
- [ ] **node_memory_Zswap_bytes was Zswapped.** procfs before v0.20.1 (in
      node_exporter 1.10.2) wrote meminfo's Zswapped into ZswapBytes, so the
      compressed pool's size was never exported and its stand-in matched swap
      used to the page, which read as zswap compressing nothing.
- [ ] **ant-looking-pretty's profile column is 320px.** It's
      `md:w-12 xl:w-3/12`, so a flex row there wraps, and spacing with only
      `gap-x` measures 0 between the wrapped items. Lists stack in a `flex-col`
      with a `gap-y`.
- [ ] **A scripted replace silently did nothing.** A Python heredoc's `\u00b7`
      became the real character, which didn't match the escape a bash heredoc
      had written to the file. Grep after a scripted edit.

- [ ] **zsh copies a redirected stream to every target.** `cmd 2>&1 >/dev/null`
      meant to keep only stderr also sent stdout down the pipe, so a secret
      `ah tool secret read` printed reached the session's output. Never redirect
      a secret read's streams to inspect it; print only its length or a hash.
- [ ] **zsh doesn't split an unquoted variable into words.** `set -- $pair` put
      the whole string in `$1`, so a loop read an empty secret and Twilio said
      401. Use `${=pair}` or an array. Seen 2026-12-26 1x, a `for p in "3309
      ant-looking-pretty"` loop cd'd into a path with the space in it.
      2026-12-29 1x: `set -- $w` over time windows gave `ah tool logs` an
      empty `--from` time.
- [ ] **`head` and `curl` weren't on the shell's PATH** partway through the
      session; `/usr/bin/curl` worked. Check a failing command exists before
      reading its silence as an answer.
- [ ] **ant-host-agent's e2e image wiped Rosetta.** It booted systemd in a
      `--privileged` container without masking systemd-binfmt, which clears
      the Docker VM's binfmt handlers, so every amd64 container after it failed
      until Docker restarted. anthill's boot-unit test host masks it, and now
      so does ant-host-agent's.
- [ ] **"45 ms for a LAN call" was neither LAN nor a NIC.** Prod's
      ant-looking-pretty and ant-on-the-web both run on antworker001, as
      `ah tool cluster services ant-on-the-web` and `*_build_info`'s `instance`
      show. Look up where both ends run before blaming the network.
- [ ] **`ah tool metrics names '.*'` is refused.** Prometheus says "match[]
      must contain at least one non-empty matcher": `.*` matches the empty
      name. Use `'.+'`. Its regex matches the whole name too: `'node'` and
      `'loki|go_gc'` match nothing, `'node_.*'` works. Seen 2026-12-31 2x.
- [ ] **zsh doesn't split `$M` either**, with `M="ah tool metrics query"`.
      Write a function, `q(){ ah tool metrics query "$1"; }`.
- [ ] **"Worktrees blow up space" is really `target/` blowing up.** A
      worktree's tracked files are ~17 MB; the root's `target/debug` was
      205 GB, 185 GB of it 841k stale files in `deps/` that cargo never
      deletes. A worktree only costs its own fresh `target/` (8.4 GB for one
      agent worktree).
- [ ] **`du --exclude` doesn't exist on macOS.** BSD `du` has no
      `--exclude`; use `-I` or measure the subdirectories.
- [ ] **`projects/ant-on-the-web/docs/api/users.md` describes an API that
      isn't there.** It documents `/api/v1/user` with `/get-profile`,
      `/submit-suggestion` and `/newsletter-signup`; the routes are
      `/api/users/...` in `src/routes/users.rs`, `/user`, `/email`,
      `/subscribe-newsletter` and more. Read the router, not the doc.
- [ ] **`registered_user_phone_number.deleted_at` looks like soft delete and
      isn't.** Migration 029 adds the column; no query sets or reads it, and
      `registered_user_with_contacts` lists every row, so a row with
      `deleted_at` set would still be a contact. `registered_user_email` has no
      such column.
- [ ] **A newsletter email isn't a newsletter row, it's the "nobody" user's
      email.** `subscribe_email` without a strong cookie adds the address to
      `registered_user_email` under the `nobody` user (`optional_authenticate`
      falls back to it), so the address is then "taken" by an account:
      `POST /api/users/email` answers 409 to a real user adding it.
- [ ] **"Already added" in `POST /api/users/email` doesn't mean verified.**
      `already_added` only checks the contact tables, which `subscribe_email`
      fills without a code, so an address on the account may never have been
      proved.
- [ ] **A CPU profile's line and column numbers are 0-based.** Reading the
      minified runtime at a frame's `lineNumber:columnNumber` as 1-based lines
      printed empty text for most frames, which looked like the wrong file.
- [ ] **Copying a deployed service's `current` copies a symlink.** `cp -r`
      of `/home/ant/service/<svc>/current` kept the link, and a `chmod` on the
      copy aimed at the live deploy (refused, nothing changed). `cp -rL` follows
      it.
- [ ] **/tmp on the hosts is private to each ssh session.** A file written to
      /tmp in one `ssh` wasn't there in the next; experiments live in
      /home/ant/exp.
- [ ] **`rsync --exclude build` drops `node_modules/next/dist/build`.** An
      unanchored exclude matches at every depth; `--exclude /build` is the
      top-level one.
- [ ] **A bench run during a deploy to the same host is noise.** One round on
      antworker002 ran while beta's ant-looking-pretty installed: a 27 s
      request and a p90 of 1049 ms.
- [ ] **`keepConnectionsAlive` said it kept Consul's connections open.** Its
      undici agent only ever served fetch; Consul's client (papi) is node:http.
- [ ] **The integration tests' fake backend shares the tests' event loop.**
      Making 30000 ants' body on each call held up its other answers ~40 ms,
      which the behind-rendering test read as the frontend idle; it showed only
      once the frontend read its answers faster.
- [ ] **A cpuprofile window that's too wide reads start-up.** Profiling a
      faster build with the slower one's 26 s window took in JIT warm-up, and
      its CPU per page looked 22 ms higher than the build it beat by 26 ms.
- [ ] **`ah dev ant-on-the-web` panics without dev's Consul.** It finds
      ant-data-farm only through service discovery, so with
      `ah dev ant-matchmaker` not running it logs ANT-ERR-044 for 40 s, then
      panics with "db connection failed: service not found: ant-data-farm",
      though the database is up on its port.
- [ ] **Eleven `run.sh` files weren't executable in git.** Packaging sets the
      mode, so the hosts never noticed, but a `dev.sh` that `exec`s its
      `run.sh`, like ant-backing-it-up's and ant-looking-pretty's
      release run, failed with "Permission denied".
- [ ] **ant-looking-pretty's build fails without `commit_sha`.**
      `next.config.js` returns it as the build id, and Next.js refuses an
      undefined one ("generateBuildId did not return a string"); `ah build`
      sets it, and `build:standalone` sets it to `test`. Seen 2026-12-26 1x.
- [ ] **Grepping a cargo build's output for "error" matches crate names.** A
      wait loop stopped at `Compiling thiserror`; `^error` is cargo's.
- [ ] **ant-data-farm's migrations' history starts at 2025-08-04.** Commit
      7dbded8 renamed every migration from `data/sql/` to `migrations/`, so
      `git log --diff-filter=A -- <migration>` dates them all to the rename.
      Find when one was written with `git log -S '<a line of it>'`.
- [ ] **An empty commit from `git log --until` made `git show` read HEAD.**
      `--until` filters on committer date and matched nothing, so
      `git show $c:path` ran as `git show :path`, the index's copy, and
      printed today's code as if it were May 2025's.
- [ ] **A bench's gap between requests slows the laptop, not the page.** With
      100 ms between requests the M-series cores idle down: a prerendered page
      measured p50 6.5 ms with the gap and 1.7 ms without. The hosts run the
      performance governor, so local runs should use `GAP=0`.
- [ ] **A worktree with node_modules symlinked to another checkout won't
      build.** Turbopack failed with "Could not find the Next.js package
      (next/package.json)"; `npm ci` in the worktree did.
- [ ] **`force-dynamic` in ant-looking-pretty's root layout isn't about
      freshness.** Prerendering a page runs the layout's and Header's backend
      calls at build time, where `lib.ts` points them at
      `http://fake.local:1` and the build fails with "fetch failed: bad port";
      it came in with "Simplify baseURI" (948fa45), no reason given.
- [ ] **A tar `--exclude` pattern matches at any depth.** Shipping a local
      standalone build to antworker002 with `--exclude 'log.*'`, to leave out
      bench logs, also dropped `node_modules/next/dist/build/output/log.js`, and
      every server died at start with "Cannot find module
      '../build/output/log'". Ship the directory whole and delete the logs on
      the far side.
- [ ] **The "contact taken meanwhile" 500 in `verification-attempt` can't
      happen one request at a time.** I put it in #3284 as a race to fix.
      `resend_*_verification_code` cancels every outstanding code for the
      contact, whoever started it, so a second user verifying the address has
      already cancelled the first user's code: the first then gets 400
      "Invalid token.", never the unique-constraint 500. Only truly concurrent
      requests reach the constraint, which keeps the data right anyway.
- [ ] **chrome-devtools-mcp answers nothing to tool calls sent before it's
      ready.** Piping requests into it with `sleep`s between them got back
      only `initialize`'s answer, and stdin closing ended the server before it
      answered the rest. A client that waits for each answer before sending
      the next worked. Every page tool also needs a `pageId`, from `new_page`
      or `list_pages`.
- [ ] **`npx playwright test` alone tests the last standalone build.** The
      fake site serves `.next/standalone`, so a changed page tests as it was
      until `npm run build:standalone` (or `npm run test:e2e`) runs. New tests
      failed with the very numbers they had before the fix.
- [ ] **A layout test passed because its address had no hyphen.** The browser
      breaks a long email only at a hyphen, so `a.b.c@example.com` overflowed
      on one line where the real `scenario-many.pending@...` wrapped. Test
      data for wrapping needs a break opportunity.
- [ ] **The profile's column was `md:w-12 xl:w-3/12`.** `w-12` is 3rem, not
      a twelfth: between 768 and 1279px wide the whole profile was 48px
      wide, and at xl a quarter of the page, which wrapped every address.
- [ ] **ant-data-farm in dev is a Docker container started outside `ah dev`.**
      Nothing records it, so `ah dev` tells it's running by its port, 3236, and
      not by a process.
- [ ] **`dev-fs` holds prod's only copies.** ant-zookeeper's
      `dev-fs/dev-fs/` reads like scratch space for dev, but its `secrets-db/`
      is every prod and beta secret and its `certs-db/` the ACME account key
      and the certificates' keys, unencrypted. Its `tmp/` beside them is 83 GB
      of real scratch.
- [ ] **`*.secret.env` and projects' `.env` look live and aren't.** Their
      names (`DB_PG_*`, `HOST_AGENT_PORT`, `TWITTER_API_*`, `MAILJET_*`) are
      from before build.cfg's `ANT_*` and one-file-per-secret; no code reads
      them, and some of their passwords no longer match.
- [ ] **A host's RAM in `images/hosts.describe.json` is
      `hardware.memory_mib`**, not under a `memory` object; a search for
      `mem_total`/`memory.total` finds nothing and reads like it isn't probed.
      Seen 2026-12-26 1x: each host is under a top-level `.hosts`, so
      `to_entries[]` on the file finds one key, `hosts`, and no hardware.
- [ ] **`tar` is aliased to `tar --disable-copyfile` in the shell.** Extracting
      fails with "Must specify one of -c, -r, -t, -u, -x" or "Option
      --no-mac-metadata is not permitted in mode -t". Call `/usr/bin/tar`. Seen
      2026-12-28 1x, unpacking a mise release.
- [ ] **`pg_replication_lag_seconds` isn't any replication's lag.** It's
      postgres_exporter's `replication` collector, a standby's time behind its
      primary; on every primary it reads 0, with or without anything
      replicating from it. A logical slot's lag is the `replication_slot`
      collector's, `pg_replication_slot_*`, which has no series until a slot
      exists.
- [ ] **ant-measuring-the-database connects to a database named
      `typesofants`** (`postgres_exporter.yml`'s `dbname`), for every database
      it probes. A Postgres without one would fail its probe, and per-table
      metrics only cover that one database.
- [ ] **Headless Chrome's window is never narrower than 500px.** `resize_page`
      to 375 gave 500px screenshots that looked like a phone's and weren't. A
      phone's width needs `emulate` with `viewport: "375x667x1,mobile,touch"`.
- [ ] **A button inside a link counted as a second line of text.** Counting
      a control's lines from a range over the whole link took the button's box
      as a line of its own; only the text nodes' rects are its lines. And a
      link within a sentence, like the terms' "Privacy Policy", wraps with the
      sentence, which isn't the bug "a control broken in two" is.
- [ ] **`npx prettier --write src` reformats files nobody touched.** It added
      trailing commas to `useTimedText.tsx`; prettier only the files changed.
- [ ] **ant-zookeeper's steps are named for a subject, not what they do.**
      `observability_log_metrics` publishes a project's log-metric rules to
      Consul for ant-lumberjack; `observability_alerts` publishes its alert
      rules for ant-monitor. Read as nouns, neither says it writes anything.
      Steps should be verbs, like `observability_upsert_log_rules`.
- [ ] **"dev" secrets aren't all dev.** `secrets/dev` holds prod's own
      Cloudflare token, Mailjet keys and Twilio account SID, auth token and
      number, byte for byte, and beta's Twilio SMS key. `ah dev ant-zookeeper`
      is the prod control plane and reads its Cloudflare token from
      `secrets/dev`, so there "dev" means "runs on the laptop", not "isn't
      prod".
- [ ] **A database_migration step "finished" without applying anything.**
      ant-zookeeper's `apply_pending` takes every file numbered above
      `max(migration_seq)` as pending, but `migration_seq` is a serial: a
      failed insert spends a value, so beta's reached 49 at migration 044 and
      045 to 047 were never applied there, each deploy reporting success. Prod
      matched only because its sequence never skipped.
- [ ] **`ah` stops working while anyone's ant-zookeeper edit doesn't
      compile.** `bin/ah` rebuilds anthill, which depends on ant-zookeeper,
      before every call; mid-deploy every `ah` call failed on someone else's
      unfinished `AnalyticsSyncSchema`. `target/debug/anthill` is the last
      build and still runs.
- [ ] **ANT-ERR numbers have no registry.** I picked ANT-ERR-189 as "next" from
      a grep that missed ant-base-db's `dump.rs`, which has it. The next free
      number is only `git grep -hoE 'ANT-ERR-[0-9]+' | sort -t- -k3 -n | tail`.
      Seen 2026-12-26 1x: 213 was free when I looked and another session's
      uncommitted work had it by my commit; look again just before committing.
- [ ] **The shell is zsh: `$VAR` holding several paths is one word.** `rustfmt
      $FILES` and `psql` wrappers in a variable failed as one path; `set --`
      and `"$@"` split them.
- [ ] **ant-archive-db was `FROM postgres:17`**, not ant-base-db like
      ant-data-farm, with a podman dev.sh, until 2026-12-24: "every database is
      built from ant-base-db" (docs/design/2026-12-13-database-hands.md) wasn't
      true of it.
- [ ] **A database's test `TestDatabase::new(project)` doesn't apply its
      migrations**; whoever connects does (ant-library-db's clients), and
      ant-zookeeper's tests apply them with `apply_pending`.
- [ ] **ant-data-farm's tables aren't in `public`**: its 001 migration sets
      the database's `search_path` to `typesofants` and makes every table
      there, while ant-archive-db's are in `public`. A sync written for
      `public` passed every test on hand-written sources and would have
      streamed nothing of ant-data-farm; only applying the real migrations
      showed it.
- [ ] **knowledge: an applied migration was edited later, so prod and beta
      differ.** 001 gained `alter database typesofants set search_path` on
      2025-07-20 (dd094508), after prod's database had run 001; beta, made
      that day, has it and prod didn't until 050. I took the difference for a
      restore that lost settings and said so, wrong: the March 2026 move's
      dump used `--create`. `git log -S` on the migration settles it.
- [ ] **ant-data-farm's `verification` table is gone**: migration 028 drops
      it for `verification_attempt`, though 021 and 031 still read as if it
      were there. Grepping for a column's `create table` found a dead table.
- [ ] **`ConsulFixture::new` panics "No ports free"** when several crates'
      suites run back to back: ant-host-agent's `secret_returns_200_deleted`
      failed so on 2026-12-24 and passed alone right after.
- [ ] **ant-data-silo's mirror of ant-archive-db looks like a replica, but
      isn't one to restore from**: migration 012 marks
      `archive_object.encrypted_dek` and `tek_derivation_key` sensitive, so
      they never stream, and without them no object can be decrypted.
- [ ] **`pg_stat_user_tables_n_live_tup` for ant-archive-db isn't its row
      count**: it equals `n_tup_ins` (archive_shard: 3423 of each), counted
      since the statistics were reset. That's probably the Postgres 18 upgrade,
      since pg_upgrade doesn't carry statistics over. Dividing table size by it
      gave ~7 KB per 150-byte row, which looked like bloat when it's actually
      soft-deleted rows that never go away.
- [ ] **`ah tool db query` (then `ah tool query`) failed the first time** with "no secret at
      .../secrets-db/prod/ant_db_hand_ah_token.secret.age". It reads the silo
      through a database hand's token, which this laptop's secrets-db doesn't
      have yet.
- [ ] **alex01 is a storage node that `services.json` doesn't list.** It's
      registered from `projects/ant-archive-storage/external-services/alex01.json`,
      and DESIGN.md's diagram and host table leave it out. Counting storage
      nodes from `services.json` gave 3 when Consul has 4 (`ah tool cluster
      services ant-archive-storage`).

- [ ] **`ah curl ant-matchmaker:infra/...` can't work.** It looks up ant-matchmaker in Consul, but ant-matchmaker isn't registered there as a service. Even with `ah dev ant-matchmaker client` joined, it reports "service 'ant-matchmaker' not found". Without the client, `2>/dev/null` hides that and it prints nothing. Reading Consul's catalog took a raw `curl localhost:9990/v1/catalog/...` against the local agent.
- [ ] **`dev-fs/processes/ant-matchmaker.json` isn't necessarily the `ah dev` you started.** It's named after the project, not the run, so it held the PID of an `ah dev ant-matchmaker` started hours earlier, not that of the `ah dev ant-matchmaker client` I'd started. I stopped the wrong one. Check a PID's start time and command before `kill -INT -<pid>`.
- [ ] **serde's `rename_all = "snake_case"` writes `Bytes32` as `bytes32`**, not
      `bytes_32`: a digit doesn't start a new word. `AnthillSecretFormat::Bytes32`
      needs its own `#[serde(rename = "bytes_32")]`.
- [ ] **`cargo test --test '*' put_blob_returns` once ran without two tests just
      added to `tests/integration/main.rs`** (46 tests, 6 matched). The same
      command with another filter right after compiled them. Check that a new
      test shows up in the run before trusting a pass.
- [ ] **`ah` doesn't run while the working tree doesn't compile.** `bin/ah` rebuilds anthill before every command, so another session's half-finished change (`SecretError` in `ant_data_farm.rs`) stopped `ah curl`, `ah tool cluster` and `ah dev ant-matchmaker client`, whose run.sh calls `ah tool secret read`. That held up an operation that had nothing to do with the change. I got around it with a shim earlier on PATH that runs the last good `target/debug/anthill`. Seen 2026-12-27 1x: another session's half-done bollard 0.22 / testcontainers 0.29 bump didn't compile ant-host-agent (`BuildInfo` has no `error`), which anthill depends on, so no anthill test ran. I tested in a `git worktree` at HEAD with only my file copied in, sharing `CARGO_TARGET_DIR`. Seen 2026-12-29 1x: another session's new fifth argument to ant-backing-it-up's `StorageNodes::new` didn't compile anthill's `ant_archive.rs`; same workaround.
- [ ] **`ah curl` prints the response body as a DEBUG log line on stderr** (`[ant-host-agent stdout] {...}`), not on its own stdout. `2>/dev/null` hides the answer, and `-s -w '%{http_code}'` prints nothing. Seen 2026-12-25 2x (checking ant-archive-fe's prod token against `/buckets`, where only the exit status, 22 or 0, told 401 from 200), 2026-12-26 1x (Loki's JSON from each ant-sawmill came
      back on stderr), 2026-12-28 1x (same, labels on 004 and 005), 2026-12-29
      3x (Prometheus's /api/v1/rules after ant-monitor's deploy; Loki's /config
      came back as `[ant-sawmill stderr]` lines, read as a local Loki).
- [ ] **`ah curl ant-siren:prod/...` fails after discovering ant-siren.**
      (`bug`) The first lookup finds antworker005, then the background worker's
      fetch of `https://service.ant-matchmaker.infra:3245/v1/catalog/...` fails
      with "dns error: nodename nor servname provided" and the command exits 1
      without calling ant-siren. Read Prometheus's `ALERTS` instead. Seen
      2026-12-29 2x.
- [ ] **`cargo fmt -p <crate>` formats every file in the crate**, not the ones
      changed: it rewrapped an `ensure!` in ant-base-db's untouched `health.rs`.
      Run `rustfmt <file>` on the files you edit instead. Seen 2026-12-24 2x,
      `cargo fmt --all` the second time, 2026-12-30 2x (ten files in
      ant-library and ant-zookeeper; three in ant-on-the-web).
- [ ] **`rg` is a zsh function here, not a binary**: Python's
      `subprocess.run(["rg", ...])` fails with FileNotFoundError. Scripts use
      `grep -r`.
- [ ] **A new project isn't deployable until ant-zookeeper-db registers it**:
      `POST /service/revision` answers "No such project" until a
      `NNN-project-<name>.sql` migration inserts it, applied with
      `migrate.sh dev`. Nothing in the project's own files says so;
      `service_revision_returns_200_every_project_services_json_runs` now
      fails for a services.json project without one.
- [ ] **ant-zookeeper can't read an artifact built before secret formats**:
      `AnthillSecret` refuses a bare name, so every artifact built before
      b866386 fails `artifact_manifest`. The silo's step reads every
      project's newest artifact, and failed on ant-matchmaker's.
- [ ] **`bin/ah deploy ... | tail` exits 0 when ah panics**: the pipe's
      status is tail's. Read `$?` without a pipe, or `set -o pipefail`.
- [ ] **Consul's catalog and health endpoints filter service meta by two
      names**: `Service.Meta.role` on `/v1/health/service`, `ServiceMeta.role`
      on `/v1/catalog/service`, which answers 500 to the other.
- [ ] **A test's `/v1/catalog/register` with `"Datacenter": "dc1"` answers
      500** against `ConsulFixture`'s agent; leave the datacenter out and it
      takes the agent's.
- [ ] **`hashring`'s `get` answers for an id that isn't a node**: it's the
      node after the id's hash, so `get(&node_id)` for a node gone from the
      ring gave another node. ant-archive's GET read placements so (fixed with
      `Ring::node`, an exact match).
- [ ] **`npx prettier --check` on a copy in the scratchpad uses another
      config** than the repository's, so a file at HEAD looked formatted there
      and reflowed in place. Check files where they are.
- [ ] **Beta's ant-backing-it-up needs `ant_backing_it_up_storage_client_auths`
      though beta has no storage nodes**: ant-zookeeper pushes every secret an
      anthill.json declares, and a missing one fails the deploy. Known when
      written, and still the first prod deploy was refused at artifact
      registration, after its build. Seen 2026-12-24 1x, 2026-12-25 1x.
- [ ] **`ah dev`'s record names a pid that isn't a process group** when `ah dev`
      runs under another process, like an agent's shell: `kill -INT -<pid>`
      answers "no such process", and `kill -INT <pid>` stops anthill and leaves
      its docker-compose, and the containers, running. The group is the
      parent's, `ps -o pgid -p <pid>`.
      Seen again 2026-12-25 1x (ant-zookeeper's record, pid 36529).
- [ ] **`scripts/lib.sh` turns on `set -euo pipefail` for whatever sources
      it**, so a grep finding nothing inside one of its functions exits the
      script before the function's own message. End such a pipeline with
      `|| true`.
- [ ] **A storage node's `{hash}.key` file has no trailing newline**: `cat`ing
      several runs them into one line, which I first read as backups deleted.
- [ ] **The Bash tool's shell is zsh**, so `source scripts/lib.sh` there fails
      on bash's `${!name}`; run `bash -c` to try a script's function.
- [ ] `knowledge` **postgres_fdw keeps a session's connection to the foreign
      server**, so a reader session opened before a password change still
      read; only a new session showed the mapping's password was wrong.
- [ ] `knowledge` **Postgres doesn't notice a dead client while its backend
      waits on a lock**: the analytics sync's backend outlived the
      ant-zookeeper that opened it, its queued lock still holding up the
      subscription's apply worker, until `pg_terminate_backend`.
- [ ] `knowledge` **A copy into a mirror table takes hours, and every DDL on
      the table waits for it**: ant-data-farm's web_action, 5.1M rows, copies
      at about 140 rows/s on antworker003's SD card, and a reboot during it
      starts it again from zero.
- [ ] `knowledge` **A deployed version older than the code a step relies on
      isn't visible from the code**: the storage nodes' `scheme` meta comes
      from ant-library's sd writer, inside ant-host-agent, whose prod build
      (803, c2b11ec) predates it, so antworker003 and antworker005 had no
      `scheme` in the catalog; only `ah tool deployments list` against
      `git log` showed it. Seen 2026-12-25 1x.
- [ ] `env` **The Bash tool's shell keeps the PATH it started with**: after
      psql moved to /opt/homebrew/opt/libpq/bin in ~/.zshrc, three anthill
      tests failed "psql: command not found" until the test run got the new
      PATH; ant-zookeeper's analytics tests too, applying ant-data-silo's
      003 .sh migration. Seen 2026-12-29 3x.
- [ ] `knowledge` **A host's quiet night looks like a log outage**:
      antworker003's host and ant-host-agent lines in Loki stopped from 02:20
      to the 05:33 reboot, which I first took for the host hanging; the night
      before was as quiet. Compare `--stats` with another night first.
- [ ] `knowledge` **A gap in `ah tool metrics` output cut by `head` isn't a
      gap**: a `--step 20m` query piped into `head -30` printed one series'
      tail and another's head, and I read ant-data-silo's metrics as stopping
      at 02:40; `pg_up` was 1 until 05:36.
- [ ] `knowledge` **An RTC-less host's own boot time is wrong**: antworker003's
      wtmp says it booted at 05:17:07 and its journal at 06:07:39, while
      `node_boot_time_seconds` says 05:33:55, which matches the scrapes. Its
      RTC (meson-vrtc) starts at 1970 until NTP steps the clock.
- [ ] `knowledge` **One host's reboot was the whole site's**: antworker003's
      "why did it reboot" was answered only by
      `ah tool metrics query 'node_boot_time_seconds' --changes`, which showed
      six hosts booting in the same 4 seconds.
- [ ] `env` **`ah tool cluster events --since 1d --host antworker003` took
      over 2 minutes**.
- [ ] `knowledge` **The Postgres image answers before it's ready**: during
      init it runs a temporary server, then restarts, so a `select 1` loop
      passed and the roles I created after it were gone by the restore ("role
      \"monitoring\" does not exist"). Wait for "PostgreSQL init process
      complete" in its logs. Seen 2026-12-25 1x.
- [ ] `bug` **`tailnet::test::rotate_api_key_leaves_only_the_new_key` fails
      in a full `cargo test -p anthill` and passes alone**: it starts a
      throwaway headscale, which seems not to come up in time beside the other
      tests (panics at tailnet.rs:635 reading its first line). Seen
      2026-12-27 1x: all four headscale tests failed with
      `--test-threads=4`, each passed with `--test-threads=1`.
- [ ] `env` **Another session's half-made change to the ant-archive crates
      stopped anthill building in the shared checkout** (ant-archive-client
      couldn't find `ant_archive`), so my changes were tested in a git worktree
      of HEAD with only my files copied in. Seen 2026-12-27 1x: another
      session's `notary::user_name` and `zookeeper_name`, half-made in
      anthill's `curl.rs` and ant-zookeeper's `main.rs`.
- [ ] `knowledge` **A `[1d]` average hid that antworker003's disk load was one
      event**: averaged over a day, it read 68% busy and 5.1s btrfs commits,
      as if the silo kept the SD card saturated. Over 30m steps it was ~97%
      busy only during web_action's first copy and its triggers (2026-12-25
      ~01:00-19:30 UTC), then back to 6-8%, as before the silo. Read a range,
      not one long-window average, before calling a host overloaded.
- [ ] `bug` **Every row the silo copied in logs a conflict when its source
      first changes it**: Postgres 18 with `track_commit_timestamp` logs
      `delete_origin_differs` (or `update_origin_differs`), 4 lines per row,
      because the copy's origin no longer exists. ant-archive's vacuum
      deleting 318,176 rows in one transaction (2026-12-25 22:55) became
      ~1.3M lines per apply attempt, pegged antworker003's CPU in journald,
      vector, dockerd and rsyslog, and stopped all of its log shipping from
      23:04 until about 01:00.
- [ ] `knowledge` **A lagging slot that's active is a stuck transaction,
      not a stopped silo**: ant_archive_db's slot was active and the silo
      received every byte, yet the lag held at 96 MB. Only the source's logs
      said why, `terminating walsender process due to replication timeout`
      every few minutes, each time partway through the same transaction.
- [ ] `data` **`ah tool db query` can't see the silo's apply workers**:
      `pg_stat_activity` shows the query role only its own backend, so
      whether an apply is running, waiting or rolling back isn't visible;
      `pg_stat_subscription` and `pg_stat_subscription_stats` are.
- [ ] `knowledge` **`ah tool metrics query 'ALERTS' --changes` gives each
      alert's start, not its end**: an alert series is always 1, so it prints
      one sample; whether it's still firing needs a query without `--since`.
- [ ] `knowledge` **A walsender timing out on a big transaction isn't a
      loop forever**: I said ant_archive_db's would retry until something
      changed; one attempt got through about 00:05, an hour after the vacuum,
      with nothing changed.
- [ ] **A colon inside a YAML flow sequence ends the scalar.**
      `update-types: [version-update:semver-major]` in `.github/dependabot.yml`
      failed to parse; quote it, `["version-update:semver-major"]`.
- [ ] **`FROM ant-base-db:18.7` in ant-data-farm's Dockerfile looks like a
      registry image but is built locally** from projects/ant-base-db, so
      Dependabot has to ignore it.
- [ ] `knowledge` **`ah` after a rebase looks hung for minutes**: `bin/ah`
      rebuilds anthill, and a rebase touches files across the workspace, so
      `ah tool secret create` printed nothing for over 2 minutes. I took it for
      a Keychain prompt and killed it at 30s; given 10 minutes it finished.
- [ ] `env` **Another session wrote to the shared checkout while a rebase was
      stopped at an `edit`**: its FRICTION.md lines made `rebase --continue`
      refuse, and its stash, made against the old commit's file, conflicted on
      pop. Stash only the other session's paths, then re-append its lines to
      the rewritten file.
- [ ] `knowledge` **A change amended into an old commit conflicts with each
      later commit that reshaped the same lines**: moving the Twilio
      key SID into a secret at 4c7337e conflicted at b866386, which made every
      `load_secret` `.parse::<Text>()`.
- [ ] `data` **Headless Chrome can't see ant-monitor-fe's dashboards.**
      Grafana redirects to /login, and the agents' service account token is
      only for `ah tool ant-monitor`, so a dashboard change is checked by its
      queries with `ah tool metrics query`, not looked at (2026-12-26).
- [ ] `bug` **deployment_verification passed an ant-notary that never
      started.** Its 893 deploy finished at 01:52 with every step green while
      spire-server exited at once on its config ("strconv.ParseInt: parsing
      \"\"") and systemd gave up restarting it (2026-12-27).
- [ ] `knowledge` **ant-zookeeper writes each host's `.env` with the manifest
      code it was built with.** One started before 81837ac2 replicated
      ant-notary without `PORT`, though HEAD's anthill-manifest exports it, so
      a manifest change reaches deploys only once ant-zookeeper restarts
      (2026-12-27).
- [ ] `knowledge` **`ah tool logs` reads one environment at a time.**
      `ah tool logs ant-notary:infra systemd:host` fails "services read
      together are in one environment"; run one per environment (2026-12-27).
- [ ] `knowledge` **A host's `/home/ant/persist` isn't always ant's group.** It's
      `ant:ant` on antworker004, `ant:docker` on 001 and 003, `root:root` on
      002, 005, 006 and 007, so a directory made in "the persist directory's
      group" was ant's only on 004. Group `ant` (gid 1001) exists on every host
      (2026-12-27).
- [ ] `env` **Building a reqwest client takes over a minute on this laptop.**
      ant-library's tls tests took 60 to 80 seconds each, nearly all of it in
      `reqwest::Client::new()` reading the system's proxies; with `.no_proxy()`
      it's 5 ms. Took a timing test to find, since nothing logs it (2026-12-27).
      Seen 2026-12-27 2x: `ah tool metrics labels` hung past 120s, while the
      same tool's queries a minute before answered at once.
- [ ] `bug` **Unwinding a deployment of the version already running changes
      nothing.** A version is its commit's, so a second deploy of the same
      commit (`898-...-b694df9a` twice, installed as `.1` and `.2`) unwinds to
      "the version before", which is itself: ant-zookeeper reported ant-host-agent
      "unwound" while antworker001 kept running `.2`, serving TLS that Consul
      didn't say it served. Seen 2026-12-27 1x.
- [ ] `knowledge` **promtool sees no series between samples more than 5 minutes
      apart.** An alert test with `interval: 1h` or `10m` found nothing at most
      eval times: an instant query looks back 5 minutes. Sample every minute.
      Seen 2026-12-27 1x.
- [ ] `data` **ant-host-agent's lines aren't in Loki.** `ah tool logs
      ant-host-agent:infra` and `:prod` found none in 3 hours; its log file on
      antworker001 (`current/logs/`) had them, like "handshake failed" each
      second. Seen 2026-12-27 1x.
- [ ] `bug` **ant-host-agent's startup scan skips services deployed with an
      older anthill.json.** antworker001's ant-matchmaker, ant-tunneler and
      ant-measuring-the-database manifests name secrets as strings, without
      `format`, so ANT-ERR-151 skips them and they keep the registration from
      before. Seen 2026-12-27 1x.
- [ ] `knowledge` **`ah tool notary join` writes a token and returns; the agent
      joins only at its next start.** Writing new-host steps, I first wrote
      that `join` waits for the agent; it restarts nothing, so the bootstrap
      restarts ant-notary-agent within the 10 minutes. Seen 2026-12-27 1x.
- [ ] `knowledge` **ant-notary-agent needs Consul to find ant-notary.** Its
      server address comes only from consul-template, so a new host needs
      ant-matchmaker before it can get a certificate, and with ant-host-agent
      mTLS-only, before anything can be deployed. Found 2026-12-27 while
      writing the bootstrap.
- [ ] `env` **`gh issue view <n> --comments` printed nothing** for #3107 and
      #3147, no body and no error; `gh issue view <n> --json title,body,comments`
      worked. Seen 2026-12-27 2x (also #3165).
- [ ] `name` **A comment in `cancel_outstanding_verifications` says "phone
      numbers are unique, so they only belong to a single user"**, but pending
      codes aren't unique per user, so it cancels other users' codes (#3107).
      Seen 2026-12-27 1x.
- [ ] `data` **A scrape target's past error is gone once it recovers.**
      ant-monitor's Prometheus doesn't log failed scrapes, and only the
      targets page holds `lastError`, for the current scrape. Debugging
      hisbaan01's 15 minutes down left only `up` and `scrape_duration_seconds`
      (1.05s failures, two 10s timeouts) to tell a refused connection, a 502
      and a timeout apart. Seen 2026-12-27 1x.
- [ ] `knowledge` **`ah tool logs` takes `--grep` as one argument and one
      environment per call.** `--grep -i 'x'` fails "unexpected argument
      '-i'" (case-insensitive is `(?i)x`), and `ant-monitor:infra
      ant-monitor` fails "services read together are in one environment".
      Seen 2026-12-27 1x.
- [ ] `data` **`ah tool metrics query` can't read one past moment.** `--from
      '2026-12-28 17:30' --to '2026-12-28 17:30'` fails "the window starts at
      ... but ends earlier, at ..." (the times are equal, not earlier). An
      instant at a past time takes a small range instead. Seen 2026-12-28 1x.
- [ ] `knowledge` **Laptop traffic to any worker goes through antworker007.**
      antworker007 is the tailnet's subnet router (192.168.1.0/24), so a
      laptop pushing data to the fleet loads 007's tailscaled (1.3 cores) and
      the home link, and every public probe's connect/TLS time goes up, except
      headscale's, which is on 007 itself. The laptop's own connections show
      up in the servers' logs as from 192.168.1.165, 007's address: an
      ant-matchmaker error "from=192.168.1.165" was the laptop's `ah dev
      ant-matchmaker client`, not antworker007. Seen 2026-12-29 2x.
- [ ] `env` **The Bash tool's shell is zsh: `$VAR` and `set -- $w` don't
      word-split.** `S='--since 10h --step 1h'; ah tool metrics query q $S`
      passes one argument and fails "unexpected argument". Write flags inline
      or use an array. Seen 2026-12-28 2x.
- [ ] `knowledge` **ant-gateway answers the probes from nginx's cache.** About
      80% of www's probe hits are `cache: HIT` at `request_time: 0.000`, so a
      probe's `processing` phase on a Cloudflare-fronted site is mostly
      Cloudflare's edge reaching the home origin, not our code. Gateway logs
      carry `cache` and `request_time` per request. Seen 2026-12-28 1x.
- [ ] `data` **Which Cloudflare colo the probes go through isn't recorded.**
      ant-gateway's log line has no `cf-ray` (whose suffix is the colo) and
      blackbox doesn't keep it, and `ssh ant@<tailnet ip>` from the laptop
      fails "Host key verification failed", so `/cdn-cgi/trace` can't be run
      from the fleet's side. There's also no probe straight to the origin, so
      the dashboard can't tell Cloudflare's time from ours. Seen 2026-12-28 1x.
- [ ] `name` **In ant-gateway's logs, `| json` turns the request's `host` into
      `host_extracted`.** `host` is already the stream label (the worker), so
      `--pipeline '| json | host="www.typesofants.org"'` finds no lines
      without saying why; `host_extracted="www.typesofants.org"` works.
      Seen 2026-12-28 2x.
- [ ] `data` **ant-gateway's `request_time` for a `STALE` hit counts the
      background refresh.** With `proxy_cache_background_update on`, a probe
      answered from the stale copy in ~0ms logs ~160ms, so the gateway's
      response-time histograms overstate what clients waited for.
      Seen 2026-12-28 1x.
- [ ] `bug` **ant-gateway's test once logged an empty `ssl_server_name`.** The
      first run after adding the field failed its SNI check; four runs since
      passed. Unknown whether curl sometimes skips SNI on `--resolve` to
      127.0.0.1 or the test read a line too early. Seen 2026-12-28 1x.
- [ ] `knowledge` **A Vector unit test sees a log_to_metric histogram as a
      distribution.** The event is `.distribution.samples[0].value`, not
      `.histogram.sum`; asserting the latter "resolved to false" with nothing
      else said. Seen 2026-12-28 1x.
- [ ] `knowledge` **The probes' wait rises every weekday 13:00-22:00 UTC.**
      Processing goes from ~45-60ms to ~85-100ms at www and 6krill alike,
      weekends and Christmas week stay flat, so a "step-up" on a Monday after
      a holiday is the weekday pattern coming back. Compare against the same
      weekday, not the days before. Seen 2026-12-28 1x.
- [ ] `knowledge` **Internet SSH scanners reach every host through the 13xxx
      forwards.** sshd logs `Invalid user ... from <public ip>` and
      `MaxStartups throttling` (about 1000 an hour on 004 and 006 on
      2026-12-29). That's the docs/libre-notes.md debugging forward, not a
      breach: all seven offer only `publickey`. Seen 2026-12-29 2x: at 21:00
      their `kex_exchange_identification` and `MaxStartups throttling` errors
      fired host.log.errors service=ssh on 003 and 004. Kaspar keeps the
      forwards, so ant-lumberjack calls sshd's errors before a login warnings.
      A wordlist of invalid users hits only 004 and 006 (about 1850 a day each
      since 2026-12-29 14:30 UTC), enough for MaxStartups to refuse the
      laptop's own SSH there now and then.
- [ ] `knowledge` **ant can't read the system journal, and Loki keeps only the
      text.** ant is in ant, lp, ants and docker, not systemd-journal or adm,
      so `journalctl -u ssh` over SSH shows nothing without sudo, and the sink
      sends `codec: text`, so a line's journal fields (SYSLOG_IDENTIFIER,
      _SYSTEMD_UNIT) aren't in Loki either. Its `app` label says the unit.
      Seen 2026-12-29 1x.
- [ ] `bug` **Deploying ant-monitor fires ant-gateway.log.errors.** Prometheus
      is down while it replays its WAL (about a minute on antworker005), and
      Grafana's queries through the gateway get `connect() failed (111:
      Connection refused)` from nginx, at error. The replay also took 2.9 of
      005's cores, enough to make 005 and 006 suspect in Consul. Seen
      2026-12-29 1x.
- [ ] `bug` **A Consul server takes 90s to stop.** On SIGTERM it leaves the
      cluster, then keeps answering "No cluster leader" until systemd's
      TimeoutStopSec kills it, so every ant-matchmaker deploy holds each
      server's host_deployment for 90s (95s on 001 on 2026-12-24, 91s on 001
      and 004 on 2026-12-29). Clients stop in seconds. Seen 2026-12-29 1x.
- [ ] `bug` **ant-matchmaker deploys 003 and 004 in one wave, and ant-notary
      is on 004.** Two of three servers restart at once, and while 004's
      agent is down (90s, see above) ant-notary isn't in the catalog, so any
      identity unit first asking for a certificate then gets none: 003 hit
      ANT-ERR-217 after 60s on 2026-12-29 and never restarted. Seen
      2026-12-29 1x.
- [ ] `bug` **ant-host-agent can't unwind to a version whose anthill.json lists
      secrets as strings.** Putting the version before back reads its
      manifest, and `"secrets": ["consul_gossip_encryption_key"]` (ant-
      matchmaker 803, 2026-12-24) fails ANT-ERR-026 "expected struct
      AnthillSecret", so the unwind 500s and leaves `current` on the new
      version with the old process still running. Seen 2026-12-29 1x.
- [ ] `bug` **A project's first deploy serving mutual TLS breaks its gateway
      route until route_proxy_update.** The hosts go first, the route last
      (`pipeline/dag.rs`), so nginx sends plain HTTP to the new TLS port until
      it flips: www's /api answered 520 from 23:14:09 to 23:14:38 for
      ant-on-the-web on 2026-12-29, from its first prod host on, not retrying the
      host still on HTTP. ant-looking-pretty's 12 s were hidden by the page cache.
      Seen 2026-12-29 2x.
- [ ] `bug` **A deploy of ant-gateway took www down for 40 s.** On 2026-12-29
      the restart job stopped the old container from 22:55:16 to 22:55:38, and
      the new one's nginx started at 22:56:15: 521 and 525 at Cloudflare
      meanwhile. Seen 2026-12-29 1x.
- [ ] `env` **The laptop's npm 11.3 drops lockfile `libc` fields.** `npm install`
      in ant-looking-pretty deleted 54 lines of `"libc": ["glibc"]`/`["musl"]`
      a newer npm wrote; the lock was edited by hand instead. Seen 2026-12-29 1x.
- [ ] `env` **macOS's bash 3.2 has no `mapfile`.** Read lines into an array with
      `while IFS= read -r`. Seen 2026-12-29 1x.
- [ ] `bug` **A deploy to antworker006 pages ant-matchmaker.log.errors on every
      host.** Load on 006 (4 cores) reached 7.5, 10.9 and 15.6 during the
      deploys at 21:20, 21:50 (ant-monitor-fe's image import) and 22:20
      (ant-data-farm) on 2026-12-29, and each other agent logged "Failed
      fallback TCP ping: timeout 1s" to 192.168.1.164:3246 until it settled.
      Seen 2026-12-29 3x, 2026-12-30 2x (ant-monitor-fe at 18:01 and 18:10,
      with ant-monitor-fe.log.errors and two handshake EOFs on 006's agent).
- [ ] `knowledge` **`ah deploy` runs on whatever code `ah dev ant-zookeeper` was
      started with.** I changed `event_loop/routes.rs` and deployed
      ant-monitor-fe with the ant-zookeeper started hours before: the gateway
      kept proxying to Grafana's old port and answered 502 until I restarted it
      and deployed again. Restart it after changing ant-zookeeper.
      Seen 2026-12-30 1x.
