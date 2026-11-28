# `ah zookeeper` and `ah host`

A programmatic interface to the fleet's state, so that questions about what is
deployed, where, and in what state are one command instead of hand-built `curl`,
`ssh` and `psql` calls. Built for agents first (JSON out), usable by humans.

## Problem

`ah` has `build`, `deploy`, `dev`, `run` and `curl`. Nothing reads state back:

- **Deployments.** ant-zookeeper has `GET /deployment/deployments` and
  `GET /deployment/deployment/{id}`, but only ant-zookeeper-fe calls them.
  Finding why `ah deploy ant-host-agent` failed meant hand-parsing JSON from
  `localhost:3235`.
- **What a host runs.** ant-host-agent only answers `GET /service/service` for
  one service at a time, with its version. It can't list services, what their
  systemd unit points at, or whether they are active.
- **Service discovery.** Consul's HTTP API listens on each host's localhost
  (port 3245), so reading the catalog takes an SSH session per host.
- **Logs.** Services log to journald and `logs/` on their host. Reading them
  takes SSH plus knowing the paths.
- **Zookeeper's own data.** Questions like "which hosts does ant-zookeeper know
  about" need `docker exec` into the database container with credentials read
  from `/run/secrets`.

Each of these is a candidate tool for the questions in `.agents/UNCLEAR.md`.

## Design

Two subcommands. Both print JSON by default (`--human` for tables), only read
unless a command says otherwise, and exit non-zero when the target can't be
reached, naming it.

### `ah zookeeper` (fleet-wide, via ant-zookeeper on `localhost:3235`)

| Command                                   | Answers                                                                    | Backed by                                  |
| ----------------------------------------- | -------------------------------------------------------------------------- | ------------------------------------------ |
| `ah zookeeper deployments [service]`      | latest finished and in-flight deployment per service: version, state, when | `GET /deployment/deployments` (exists)     |
| `ah zookeeper deployment <id> [--failed]` | every node with its state and error, or only failed ones                   | `GET /deployment/deployment/{id}` (exists) |
| `ah zookeeper hosts`                      | hosts in services.json vs ant-zookeeper's `host` table, with architecture  | new `GET /hosts`                           |
| `ah zookeeper retry <node-id> --yes`      | retry a failed node (writes, needs `--yes`)                                | `POST /deployment/retry` (exists)          |

### `ah host <host>` (one host, via its ant-host-agent on port 3232)

`<host>` takes the same forms as `ssh2ant`: `001`, `antworker001`, or the full
name.

| Command                                                  | Answers                                                                                                                       | Backed by                                       |
| -------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------- |
| `ah host <host> services`                                | every typesofants unit: active state, slice, the install directory its unit resolves to, installed version, `current` version | new `GET /service/services`                     |
| `ah host <host> logs <service> [--since 1h] [--grep re]` | journald lines for one unit                                                                                                   | new `GET /service/logs`                         |
| `ah host <host> consul [service] [--port 3245]`          | the local Consul agent's catalog with `ServiceMeta`                                                                           | new `GET /consul/catalog`, proxied to localhost |
| `ah host <host> facts`                                   | OS, kernel, systemd, docker, sshd settings, the same data as `images/*.describe.json`                                         | new `GET /facts`                                |

`ah fleet <command>` runs an `ah host` command on every host in services.json
and merges the results, so "the version of ant-host-agent on every host" or
"every Consul registration without a role" is one call.

## New endpoints

- **ant-zookeeper `GET /hosts`:** reads the `host` table and services.json.
  Would have shown that antworker008 and 009 are in services.json but not in the
  table, which is why every pipeline touching them panics with `"host exists"`.
- **ant-host-agent `GET /service/services`:** what `systemd/scan.rs` already
  computes at startup (units in `typesofants.slice`, `FragmentPath`, install
  directory, `anthill.json`), returned instead of only used for registration.
  Would have shown that units on antworker001 resolve to old version directories
  rather than `current`.
- **ant-host-agent `GET /service/logs`:** `journalctl -u <service>.service` with
  `--since` and a line limit.
- **ant-host-agent `GET /consul/catalog`:** forwards to the local agent on 3245.
- **ant-host-agent `GET /facts`:** runs the same checks as
  `scripts/probe-systemd.sh`, `scripts/probe-dockerd.sh` and `sshd -T`,
  read-only.

ant-host-agent has no authentication and listens on `0.0.0.0` (see
`2026-11-15-secrets.md`). Logs and facts are new information to expose on the
LAN, so these endpoints should land after, or together with, binding it to the
WireGuard address.

## What this answers from `.agents/UNCLEAR.md`

| Question                                                         | Command                                             |
| ---------------------------------------------------------------- | --------------------------------------------------- |
| Logs from past `ant-backing-it-up` runs                          | `ah host <host> logs ant-backing-it-up --since 30d` |
| Which host runs `ant-backing-it-up`, was the old one deactivated | `ah fleet services`, filtered by service            |
| antworker008 and 009 systemd, docker, sshd                       | `ah host 008 facts`                                 |
| Anything running docker as `ant` outside antworker001            | `ah fleet facts` (docker process users)             |
| Do the hosts have a TPM                                          | `ah fleet facts`                                    |
| Consul history behind `server_rejoin_age_max`                    | `ah host <host> logs ant-matchmaker --since 180d`   |

Not covered, because they live in a service's own data rather than in the fleet:
the `b-typesofants` bucket contents, ant-archive object counts and storage node
capacity, ant-fs backups and `ant-backing-it-up-db` rows, and ant-archive client
usage. Those need commands on the services that own the data (for example
`ah archive …`) and are out of scope here.

## Order

1. `ah zookeeper deployments | deployment | retry`: only client code, the
   endpoints exist.
2. `GET /hosts` and `ah zookeeper hosts`.
3. After ant-host-agent is WireGuard-only: `services`, `consul`, `logs`,
   `facts`, then `ah fleet`.
