# Distributed projects

No single failing instance of the frontend (ant-looking-pretty), the backend
(ant-on-the-web), or the gateway (ant-gateway) takes typesofants.org down. Then
the same question for every other project: is it distributed, what would it
take, or why it can't be, and what it costs.

## Today

### The fleet

- Hosts and what they run are `services.json`. antworker001 to 007 are Libre
  Computer AML-S905X-CC boards: 4 Cortex-A53 cores, 1947 MiB of memory, btrfs on
  an SD card, 100 Mbps ethernet (`images/hosts.describe.json`). antworker008 and
  009 are x86 and run only the per-host projects. hisbaan01, alex01 and greg01
  are friends' hosts, `auto_deployable: false`.
- Every antworker is on one LAN, `192.168.1.0/24`, behind one router and one
  public IP, which ant-naming-domains (ddclient, on antworker001) keeps
  `ip.typesofants.org` pointed at.
- A project runs one instance per host that lists it in `services.json`. More
  instances means listing it on more hosts; `ah build` then builds it for those
  hosts' architectures, and ant-zookeeper deploys prod in waves of 1, 2, 4, 4,
  ... hosts (`pipeline/dag.rs`).

### How a request reaches a service

- The router forwards ports 80 and 443 to one LAN address, antworker001's
  (`docs/production-guide.md`), where ant-gateway (nginx, Docker) listens on
  both (`ant-gateway/nginx.conf`).
- Public names are CNAMEs to `ip.typesofants.org`, proxied by Cloudflare in prod
  only; internal names are CNAMEs to `_gateway.typesofants.org`, which points at
  the first host in `services.json` running ant-gateway
  (`event_loop/route_dns.rs`, `record_for`, `gateway_hosts(..).next()`).
- A route's upstream is every host `services.json` runs the project on in that
  environment (`event_loop/routes.rs`, `hosts_running`), each written as
  `server host:port max_fails=3 fail_timeout=10s` with `keepalive 16`
  (`ant-gateway-config/src/render.rs`). nginx already balances between several
  instances and passes over one that refuses connections. The list changes only
  at the project's `route_proxy_update` step, and that step already sends the
  routes to every host running ant-gateway-config.
- The cached `/` of ant-looking-pretty is kept per gateway for 10 seconds,
  `proxy_cache_use_stale updating` (`render.rs`).

### How a service reaches another

- Through Consul (ant-matchmaker): Rust services with
  `ant_library::sd::reader::ServiceDiscovery`, ant-looking-pretty with
  `src/server/discovery.ts`, consul-template in ant-lumberjack and ant-monitor.
  Lookups ask for `passing` instances of the caller's role or `infra`, except
  consul-template's in ant-lumberjack and ant-notary-agent, which take
  ant-sawmill and ant-notary whatever their health (`sink.yaml.ctmpl`,
  `agent.conf.ctmpl`): Vector buffers on disk and spire-agent retries.
- **A restarting agent keeps its host's registrations** (`consul.hcl`,
  `leave_on_terminate = false`). The host is failed until it's back, its
  services critical; only ant-host-agent removes a service, by deregistering
  it (`ant-matchmaker/tests/restart.sh`).
- **A registration has no check of its own** (`sd/writer.rs`, `Checks: vec![]`).
  "Passing" means the node's agent is alive, not that the process answers. A
  crashed ant-on-the-web on a live host stays discoverable.
- **`resolve` returns the first instance** (`sd/reader.rs`, `resolve`;
  `discovery.ts`, `found[0]`). Callers using it never spread load, and never
  move to a second instance while the first is registered. Callers of `resolve`:
  ant-looking-pretty's server-side fetches to ant-on-the-web, ant-on-the-web's
  Postgres pool (`sd/pg.rs`) and its calls to ant-printing-press, and
  ant-archive's clients (`ant-archive-client`). `resolve_all` is used by
  ant-archive's placement and `ah curl`.
- Consul servers are on antworker001, 003 and 004 (`-bootstrap-expect=3`); every
  other host runs an agent.

### Deployments

- `deployment_verification` checks the host's agent reports the new `VERSION`
  installed (`event_loop/deploy.rs`, `verify_deployment`), not that the service
  serves. A version that starts and answers 500s passes, and the next wave goes.

### What each project holds, and how many run

Prod instances from `services.json`.

| Project                                                                                      | Prod hosts                  | State                                                                                                                           | Distributed today                                                         |
| -------------------------------------------------------------------------------------------- | --------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| ant-gateway                                                                                  | 001                         | nginx cache, routes from ant-gateway-config                                                                                     | No. The router forwards to one address                                    |
| ant-gateway-config                                                                           | 001                         | the routes, written into the gateway's `routes.d`                                                                               | One per gateway; ant-zookeeper already pushes to all                      |
| ant-looking-pretty                                                                           | 001                         | none (Next.js standalone, `generateBuildId` = commit)                                                                           | No, one instance                                                          |
| ant-on-the-web                                                                               | 001                         | in-memory rate limits (`tower_governor`, `lib.rs`, `routes/prints.rs`); sessions are JWTs, 5 days, signed with the `jwt` secret | No, one instance                                                          |
| ant-data-farm                                                                                | 006                         | Postgres, `PERSIST_DIR/database-files`                                                                                          | No                                                                        |
| ant-naming-domains                                                                           | 001                         | none (ddclient)                                                                                                                 | No                                                                        |
| ant-printing-press                                                                           | 005                         | a USB printer (`routes/print.rs`, `UsbDriver`)                                                                                  | No                                                                        |
| ant-archive                                                                                  | 004                         | none; the vacuum's lease is a row in ant-archive-db (`DESIGN.md`)                                                               | Built for many, runs one                                                  |
| ant-archive-storage                                                                          | 003, 005, hisbaan01, alex01 | blobs on disk                                                                                                                   | Yes: 3 copies of every chunk                                              |
| ant-archive-db                                                                               | 006                         | Postgres                                                                                                                        | No                                                                        |
| ant-backing-it-up                                                                            | 003                         | none; dumps ant-data-farm hourly from a loop in `main.rs`                                                                       | No                                                                        |
| ant-monitor                                                                                  | 005                         | Prometheus TSDB on disk                                                                                                         | No                                                                        |
| ant-siren                                                                                    | 005                         | Alertmanager silences and notification log                                                                                      | No                                                                        |
| ant-sawmill                                                                                  | 005                         | Loki, `replication_factor: 1`, in-memory ring, filesystem chunks (`loki.yaml`)                                                  | No                                                                        |
| ant-monitor-fe                                                                               | 006                         | Grafana's SQLite in `PERSIST_DIR/grafana_storage`: dashboards written by `ah tool ant-monitor write`, users, sessions           | No                                                                        |
| ant-just-checking-in                                                                         | 004                         | none (blackbox exporter)                                                                                                        | No                                                                        |
| ant-who-tweets                                                                               | 005                         | none; tweets on a cron (`main.rs`)                                                                                              | No                                                                        |
| ant-switchboard                                                                              | 007                         | headscale's `db.sqlite`, Noise and DERP keys; the embedded DERP                                                                 | No                                                                        |
| ant-matchmaker                                                                               | every host                  | Raft on the 3 servers                                                                                                           | Yes: survives one server lost                                             |
| ant-tunneler                                                                                 | every host                  | node key                                                                                                                        | Per host; only 007 is the subnet router (`ANT_TUNNELER_ADVERTISE_ROUTES`) |
| ant-host-agent, ant-lumberjack, ant-worker-node-metrics-exporter, ant-measuring-the-database | every host                  | per host                                                                                                                        | Per host by design                                                        |
| ant-zookeeper, -db, -fe                                                                      | the laptop                  | deployments; secrets in the Keychain                                                                                            | No, and off the serving path                                              |

antworker001 alone runs the gateway, its config, the frontend, the backend,
ant-naming-domains and a Consul server: losing that one board takes the site
down. Losing antworker006 takes the database, and with it every page that reads
an ant.

## Ways to distribute something

Each project below uses one of these. Most of them already exist somewhere in
the repository.

1. **Interchangeable replicas behind a balancer.** Any instance answers any
   request. Needs a balancer that knows which instances are alive: nginx's
   upstreams for traffic from outside, Consul with checks for traffic inside.
   Fits stateless services.
2. **Active and standby, by lease.** Every instance runs; one holds a lease and
   does the work, the others wait to take it over. ant-archive's vacuum already
   does this with a row in its database; Consul sessions (`consul lock`) do it
   without one. Fits singleton work: cron jobs, anything that must not happen
   twice.
3. **Replicated state with an elected leader.** One writer, copies that follow
   it, and something that picks a new writer when it dies. Postgres streaming
   replication with Patroni, using Consul as its store, is this. Fits databases.
4. **Independent copies, deduplicated after.** Two instances each do all the
   work without talking, and whatever reads them deals with there being two: two
   Prometheus scraping the same targets, two Lokis written to by the same
   Vector, Alertmanagers gossiping so only one posts. Fits third-party systems
   that assume one host and have no clustering short of object storage.
5. **A floating address.** Something that can only point at one address, like
   the router's port forward, points at an address that moves between hosts
   (VRRP, keepalived). Fits the ingress.
6. **Fast rebuild instead.** What can't run twice (a USB printer, headscale's
   SQLite) gets its state backed up and a documented way to bring it up on
   another host.

## Plan

In order: each step is worth having on its own, and the later ones lean on the
earlier ones.

### 1. Discovery tells a live instance from a dead one

- ant-host-agent registers each service with a Consul check: HTTP on a health
  path for a `webservice`, TCP on the primary port otherwise. The check's
  interval and deregistration delay are chosen once, for every service. Every
  caller already asks for `passing` instances, so a crashed process drops out of
  every lookup with no change to callers.
- `resolve`, in Rust and TypeScript, picks among the passing instances rather
  than the first, so traffic spreads and a dead first instance doesn't pin every
  caller to it. A Postgres pool is the exception: it must keep resolving to the
  primary (step 4).
- `deployment_verification` also checks the service is passing in Consul on that
  host, so a version that starts and doesn't serve stops the pipeline before the
  next wave.

Costs: a check per service per host, every few seconds, on 2 GB boards, which is
small. Detection is as slow as the check interval. Services without a port
(ant-who-tweets, ant-tunneler) have nothing to check but their unit.

### 2. Two frontends and two backends

- `services.json` lists ant-looking-pretty and ant-on-the-web in prod on a
  second host. Nothing else changes for the gateway: the route's upstream gets
  both, nginx balances, and passes over an instance that refuses connections. A
  connection refused before the request was sent is retried on the other
  instance, POSTs included; nginx doesn't resend a non-idempotent request it had
  sent.
- **ant-on-the-web** holds nothing a second instance needs: JWTs are checked
  with the shared `jwt` secret, everything else is in ant-data-farm. Its rate
  limits are per process, so two instances allow twice the rate, and a client
  alternating between them gets each instance's allowance. This matters most for
  `/prints`, whose burst of 1 protects a physical printer. Choices:
  - accept double;
  - halve the limits per instance, which stays wrong whenever one is down;
  - keep the counters in ant-data-farm, one more query per request;
  - send a client to the same instance every time (`hash` in the upstream on the
    client's address), which also changes failover to "that client's instance
    first".
- **ant-looking-pretty** holds nothing either, except one thing a rolling deploy
  breaks: a page served by the new version asks for its `/_next/static/...`
  files, and half of those requests reach the old version, which answers 404
  (the build ID is the commit, `next.config.js`). Choices:
  - the gateway retries a 404 under `/_next/static/` on the other upstream
    (`proxy_next_upstream error timeout http_404` in that location): a new route
    option in anthill.json, rendered by `render.rs`;
  - each build carries the previous build's static files, so both versions can
    answer for both;
  - both instances deploy in one wave, losing the rolling deploy.
- The second host needs the memory. Running each on an x86 host (008 or 009,
  which run only per-host projects) means building ant-looking-pretty for x86
  too, which `ah build` does once `services.json` lists it there.

This step alone protects against a crashed frontend or backend process, and
against losing the second host. It doesn't protect against losing antworker001
while the gateway is there.

### 3. Two gateways

The router forwards to one address. Ways around that:

- **A floating LAN address (recommended).** Two hosts run ant-gateway,
  ant-gateway-config and keepalived. keepalived holds one free LAN address, say
  `192.168.1.250`, on whichever host is master, and moves it in a few seconds
  when that host stops or its nginx stops answering (a check script).
  - The router forwards 80 and 443 to that address once, and never needs
    changing when a gateway moves.
  - `_gateway.typesofants.org` points at the address instead of the first
    gateway host (`route_dns.rs`), so internal names move too.
  - Both gateways already get every route (`routes.rs` loops over every
    ant-gateway-config) and the certificate (`routes/cert.rs` writes it per
    environment; a deploy pushes it to every host).
  - keepalived needs `CAP_NET_ADMIN` and the host's network: a host unit, or a
    container with `network_mode: host`. Unicast VRRP (`unicast_peer`) avoids
    depending on multicast.
  - If the two gateways lose sight of each other while both are up, both claim
    the address. Each nginx can serve every request, so the cost is ARP flapping
    until they see each other again, not wrong answers.
  - Each gateway keeps its own 10-second cache.
  - Whether the router accepts a forward to an address no DHCP lease holds, and
    follows the address's gratuitous ARP, has to be tried.
- **Cloudflare Tunnel.** cloudflared on two or more hosts connects out to
  Cloudflare, which spreads requests over the live connectors. No port forward.
  It only carries names Cloudflare proxies, which is public prod (`record_for`):
  beta's names aren't proxied, because the free certificate doesn't cover
  `*.beta.typesofants.org`, and internal names only resolve on the LAN. Those
  keep needing one gateway, or the floating address anyway. It makes Cloudflare
  the only way in, and a tunnel credential another secret.
- **Not possible:** several A records, since there's one public IP; and the
  router choosing between hosts, which home routers don't do.

ant-naming-domains runs on two hosts: ddclient writes the same address from
both, and either keeps `ip.typesofants.org` current alone. Costs twice the
Cloudflare API calls.

### 4. The database

With two backends, ant-data-farm on antworker006 is what one board failure takes
down next.

- **Streaming replica, promoted by hand.** A second ant-data-farm follows the
  primary. Only the primary registers as `ant-data-farm` in Consul, or the pool
  could resolve to a read-only copy. Failover is a person running a promote and
  re-registering. With asynchronous replication a failover loses the last
  commits not yet sent.
- **Patroni, with Consul as its store (recommended once a replica exists).**
  Patroni runs beside each Postgres, holds the leader key in Consul, promotes a
  replica when the leader's key expires, and registers each member in Consul
  with its role. `ServiceDiscovery` resolves only the `primary`-tagged member
  for a pool. The Consul cluster's quorum is what stops two primaries, so it
  inherits Consul's tolerance: one server lost.
  - Synchronous replication loses no commit on failover but stops writes while
    the replica is down, unless Patroni's non-strict synchronous mode drops back
    to asynchronous, which brings the loss back for that window.
  - The ant-data-farm image becomes Postgres plus Patroni (Python).
- **What follows the primary.** The `database_migration` step
  (`event_loop/migrate.rs`), ant-db-hand on the `hand` port, and
  ant-measuring-the-database must reach the primary. ant-backing-it-up's dump
  can read a replica and spare the primary.
- **Costs.** Every write goes to two SD cards, and the WAL with it; two Postgres
  on 2 GB boards; Patroni's failover is a new way to be wrong.
- The hourly dumps to ant-archive (ant-backing-it-up) are the fallback either
  way: up to an hour of writes lost, and a restore by hand.

ant-archive-db is the same problem and the same answer, for the archive.

### 5. Observability, pairs and deduplication

None of these is on the site's path. Each one down loses sight, not the site.

- **ant-monitor (Prometheus): two identical instances.** Both find the same
  targets in Consul and evaluate the same rules. Both already send alerts to
  every ant-siren they find (`prometheus.yml.ctmpl`, `consul_sd_configs` on
  `ant-siren`). What reads them sees two slightly different TSDBs: Grafana and
  `ah tool metrics` reach `https://ant-monitor.typesofants.org`, a gateway route
  that would alternate between the two, so graphs jitter and a gap on one shows
  half the time. A route that sticks a client to one instance (`hash`) still
  shows that instance's gaps. Instead ant-monitor-proxy, a new project running
  Thanos Query, merges both: a Thanos sidecar next to each Prometheus serves its
  local TSDB over gRPC (`ports.grpc`), and Query dedups the two by a `replica`
  external label, the host, following one and filling its gaps from the other.
  The label is dropped from alerts (`alert_relabel_configs`), so both send the
  same alerts. The sidecar's upload to object storage is optional, and none is
  needed for this. Grafana (`ANT_MONITOR_URL`) and `ah tool metrics` read
  `ant-monitor-proxy.typesofants.org`. ant-monitor runs on antworker003 and
  antworker007, ant-monitor-proxy on antworker004 and antworker005: Prometheus
  peaks near 800 MB, too much next to ant-gateway on 001 or ant-data-farm
  on 006. Every new connection is mTLS from the first deploy: the sidecar to
  Prometheus over loopback, ant-monitor-proxy to each sidecar's gRPC, and
  Grafana, ant-gateway and `ah` to ant-monitor-proxy, which admits its
  `tls.callers`. Thanos documents no reload of its TLS files, so both Thanos
  processes restart through `tls.reload` on a new certificate unless its source
  shows they re-read them. Costs: every target scraped twice, the TSDB on two SD
  cards. Mimir, and long-term storage past the 30 days, need an S3-compatible
  object store, which ant-archive's API isn't. Design: #3272.
- **ant-siren (Alertmanager): a cluster.** Alertmanager gossips with its peers
  (`--cluster.peer`) so only one posts each alert, and silences reach both. Two
  instances without it send every message twice. Peers come from Consul, as
  consul-template does elsewhere. The gossip port, bound by Alertmanager itself,
  is a typed `ports.gossip` in anthill.json, which ant-matchmaker's gossip port
  moves to from build.cfg. Gossip is mTLS (`--cluster.tls-config`,
  `RequireAndVerifyClientCert` against `roots.pem`), which makes it TCP only
  (`cluster/tls_transport.go`). That transport loads its certificate once, at
  start, so ant-siren restarts through `tls.reload` on each new one. ant-siren
  runs on antworker004 and antworker005, neither of them ant-monitor's, so
  alerting survives any one host. Design: #3273.
- **ant-sawmill (Loki): two independent copies.** Loki's own replication needs
  its chunks in shared object storage; on the filesystem store (`loki.yaml`)
  every instance has its own, so a replicated ring isn't possible without S3.
  Instead ant-lumberjack sends to every ant-sawmill: one Vector sink each, where
  `sink.yaml.ctmpl` today picks one. Each sink has its own disk buffer (256 MiB,
  `when_full: block`), so a Loki down for a while gets its logs once it's back,
  up to the buffer; past that its copy has a gap, and `block` holds up the other
  sink too unless it changes. Reads stick to one, as for Prometheus. Costs: logs
  cross the LAN twice and are stored twice, 30 days each.
- **ant-monitor-fe (Grafana): shared database or dashboards as files.** Two
  Grafanas share nothing while each has its own SQLite. Pointed at a shared
  Postgres (`GF_DATABASE_TYPE`), they share dashboards, users and sessions, and
  that database must then be as available as Grafana (step 4). Alternatively
  dashboards live in the repository and are provisioned, making Grafana
  stateless, but provisioned dashboards aren't saved through the API, which is
  how `ah tool ant-monitor write` changes them today. Grafana's
  `grafana_storage` isn't backed up by anything today (ant-backing-it-up dumps
  only Postgres databases).
- **ant-just-checking-in: more of them.** Blackbox probes from two hosts are two
  vantage points. Its alerts aggregate over `instance` (`min by`), or each
  failure alerts twice.

### 6. Singletons, by lease

- **ant-who-tweets.** Two would tweet twice. Every instance runs, and one holds
  a Consul lock (or a lease row in ant-data-farm, like ant-archive's
  `archive_job`) around each cron run. Off the site's path.
- **ant-backing-it-up.** Its hourly loop would dump twice with two instances:
  twice the archive space, nothing worse. The same lease makes it one dump. Its
  HTTP API is already fine with several.
- **ant-archive.** Built for several: `services.json` lists it on a second host.
  Its clients use `resolve`, so this waits for step 1.

### 7. Platform

- **ant-matchmaker.** Three servers survive one lost. Five survive two: every
  Raft write then goes to five SD cards. antworker001 being both a server and
  the gateway stops mattering after step 3.
- **ant-tunneler.** A second host setting `ANT_TUNNELER_ADVERTISE_ROUTES` makes
  a second subnet router for the LAN; Tailscale clients move to the other router
  when one goes. Needs headscale to support several routers for one route.
- **ant-switchboard (headscale): rebuild, not replicate.** headscale is one
  process on SQLite with no clustering. While it's down, the tailnet keeps its
  last network map: connections keep working, nothing new joins, keys don't
  rotate. Its embedded DERP is the relay for connections that can't go direct; a
  standalone DERP server on another host, listed in the DERP map, keeps that
  part up. The rest is a backup of `db.sqlite` and its keys, and a documented
  move to another host, with the router's forwards for TCP 3267 and UDP 3478.
- **ant-zookeeper, ant-zookeeper-db, ant-zookeeper-fe.** Run on the laptop, with
  secrets in its Keychain (`main.rs`, `Keychain::secrets_db()`). While it's off
  nothing deploys and the certificate isn't renewed; renewal starts at 60 days
  left (`routes/cert.rs`), so the laptop being off is fine for weeks. Moving it
  onto the fleet is a different design (where secrets live). Not part of this
  one.

### Not possible

- **ant-printing-press.** It drives a USB printer plugged into one host. A
  second instance has no printer. What can change is that the site doesn't care:
  a failing print is a failed `/prints` request and nothing else.
- **The house.** Every antworker shares one router, one internet connection, one
  public IP and one power supply. All of the above protects against a board, an
  SD card or a process failing, not against the house going dark. Surviving that
  means a database off-site, reached over the tailnet from boards at home with
  its latency, on friends' hosts that aren't deployed to automatically. That's
  out of scope here.

## Tests

Named as `CLAUDE.md` says.

- Consul checks: `ant-library/tests/integration/sd.rs`, against a real agent: a
  service registered with a check on a port nothing serves isn't resolved, and
  is once something serves it; `resolve` spreads over several.
- ant-host-agent's integration tests: a deployed service's registration has its
  check.
- `ant-gateway/tests/run.sh`, against the built image: a route with two
  upstreams, one stopped, answers every request; a `/_next/static/` request the
  first upstream 404s is answered by the second.
- keepalived: two gateways in containers on one Docker network, each with
  `NET_ADMIN`; stopping the master's nginx moves the address, and requests to it
  keep being answered.
- Patroni: Consul and two ant-data-farm members in containers; stopping the
  primary, a client using `ServiceDiscovery`'s pool writes to the new one.
- ant-siren: two Alertmanagers clustered, one alert, one message at a fake
  Discord webhook.
- ant-lumberjack's `tests/run.sh`: two ant-sawmill registrations, both get every
  line; one stopped and restarted gets the lines it missed.
