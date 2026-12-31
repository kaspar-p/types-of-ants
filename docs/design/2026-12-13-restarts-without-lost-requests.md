# Restarts without lost requests

A deployment restarts a service without refusing or dropping a request, and
ant-host-agent deploys itself like any other service: without failing its own
deployment, without breaking other deployments in flight on its host, and
running the version before again when the new one can't start.

## Today

- `enable_service` (`ant-host-agent/src/routes/service.rs`) points `current` at
  the new installation and `previous` at the old one, then restarts the unit and
  polls systemd until it's active (`systemd::restart_unit`). A version that
  fails to start gets the symlinks back and the version before restarted.
- For ant-host-agent itself, that restart stops the process serving the request.
  Its `host_deployment` steps fail with "connection closed before message
  completed", although the host ends up on the new version, and its deployments
  never finish. `ah deploy --all` leaves it out (`DEPLOYED_ALONE`), because
  every other deployment's requests to the agent die with it.
- No Rust service except ant-zookeeper handles SIGTERM: `axum::serve` without
  graceful shutdown. A stop resets requests in flight, and between the old
  process exiting and the new one binding, connections are refused. Almost every
  service runs as one instance per environment.
- A new agent that can't start, like a binary for another architecture, leaves
  the host without an agent, and nothing on or off the host can roll it back.

## Plan

### 1. The socket outlives the process

A project served by `ant_library::serve` is `"archetype": "webservice"` in its
anthill.json. ant-host-agent writes a `{service}.socket` unit beside its `.service`, one
`ListenStream=` for each of its `ports` (primary, metrics, config, each once),
and the service unit takes it with `Sockets=`. systemd holds the ports across a
restart, and the kernel queues connections until the next process accepts them,
the version before included when a new one fails to start. A connection to a
stopped service's socket starts it again, so disabling a service stops and
removes its socket too.

`ant_library::serve::listener(port)` takes the socket systemd passed
(`LISTEN_FDS`) whose bound port is `port`, or binds the port itself in dev and
tests. `Telemetry::serve` takes the metrics port the same way.
`ant_library::serve::serve` does three things on SIGTERM:

- It stops accepting. New connections stay queued on systemd's socket for the
  next process.
- It answers requests on the connections it has for 500ms more, each response
  with `Connection: close`. A connection accepted just before the stop has its
  request on the way, and a client reusing an idle one may be sending one.
- It finishes the requests in flight, then returns.

Every Rust service's `run.sh` `exec`s its binary, so the socket reaches it.
`current` and `previous` don't change: a restart runs `current/run.sh`.

systemd 249 restarts a service that bound its port itself onto a new socket for
it: the restart stops the process before it starts the socket.

When `enable_service` fails, it writes the units again from the anthill.json of
the version before, before running that version again. The new version may be a
webservice where the old one isn't, and its units would hand the old one a
socket and wait for it to report ready.

Rust services that serve with it: ant-archive, ant-archive-storage,
ant-backing-it-up, ant-gateway-config, ant-host-agent, ant-on-the-web,
ant-printing-press. A server is the main task in ant-archive and
ant-backing-it-up as well, so their background loops stop with the process once
it has drained.

### 2. Units report ready: `Type=notify`

A webservice's unit is `Type=notify`.
`ant_library::serve::serve` tells systemd it's ready (`READY=1`) as it starts
serving, once the service has started up, so "active" means serving. One that
never does within `TimeoutStartSec` failed to start, like one that crashes.

### 3. ant-host-agent restarts itself without waiting on itself

For its own unit, `enable_service` switches the symlinks, queues the restart
and answers `202 Accepted`. Its drain finishes the other requests in flight, and
new ones queue on the socket. ant-zookeeper's `deployment_verification` step
calls `GET /service/service` on the host and compares the `VERSION` of the
installation `current` points at with the version it deployed. It waits up to
60 seconds for an agent that doesn't answer, like one restarting itself, and
fails at once on another version. More health checks come later.

### 4. A rollback outside the agent

- Once listening, the agent points `/home/ant/service/ant-host-agent/last-good`
  at the installation it runs from, its working directory. Only an installation
  that started on this host lands there, and eviction keeps it.
- The agent's unit has `OnFailure=ant-host-agent-rollback.service`. When the new
  agent crashes into its start limit, or never reports ready, systemd runs
  `last-good/ant-host-agent-rollback`: a second binary of the ant-host-agent
  crate, built and shipped with it, that runs what `enable_service` runs to go
  back: `current` at `last-good`, the start limit reset, the unit started. When
  `current` already is `last-good`, or nothing has started on the host yet, it
  leaves the unit failed.
- The agent writes the rollback unit on startup, as it does
  `typesofants.slice`.

### 5. Then

`DEPLOYED_ALONE` drops ant-host-agent: `ah deploy --all` deploys it with the
rest, and leaves out only ant-matchmaker.

## Tests

- `ant-host-agent/tests/e2e`, run by `cargo test`: the hosts' Ubuntu 22.04 and
  systemd 249 booted in a container (testcontainers), the agent built for it in a
  `rust:bullseye` container of the daemon's architecture, installed by a
  temporary agent as on a new host, then deployed over
  its API as ant-zookeeper does. Assertions are on what systemd and the
  filesystem report: the unit's state, the installation its process runs, where
  `current` points. Also on what a client sees: pings sent the whole time the
  agent deploys itself, alternating between a reused and a new connection, and
  none of them fails.
- `tests/integration`'s in-memory systemd (`systemd::memory`) reads the unit
  files it's given (`Type=`, `Sockets=`, `ListenStream=`).
  - Each fake process acts as its installation's anthill.json says: a
    webservice takes the sockets it's handed and reports ready. Others bind
    their ports themselves, and exit when one is taken.
  - It records which ports stopped accepting connections at some moment
    (`dropped`), so tests assert that a deploy refused no connection.
  - The rollback and socket logic are tested against it.
- The verification, in ant-zookeeper's `tests/integration`, against a real
  ant-host-agent on the in-memory systemd.

## Not covered

- Docker services (ant-gateway's nginx, the databases) and third-party binaries
  (Consul, Prometheus, Loki, Vector) can't take a systemd socket. They keep a
  short gap at restart. A Docker project restarts only when its units change:
  otherwise Compose recreates only the containers whose config or image
  changed, and a database's hand is a container of its own, so a version that
  changes only the hand or the migrations leaves the database running.
- ant-matchmaker's restart takes Consul away from a host's deployments.
- ant-zookeeper listens on 127.0.0.1 only, and a socket unit with a bare port
  listens on every address, so it keeps binding itself. It already drains on
  SIGTERM.
- ant-who-tweets serves only metrics, and ant-looking-pretty is Node: neither
  uses `ant_library::serve`.
- A request still running when systemd's `TimeoutStopSec` (90s) runs out, like
  a large upload to the agent, is killed with the process.
