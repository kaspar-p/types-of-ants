# Kernel and host logs

Issue #3260. A host's kernel messages, like a disk's checksum errors, and the
errors of the OS's own units are found from a laptop with one `ah` command, and
a disk that starts failing raises an alert before anyone reads a log.

## How it works

### Shipping: ant-lumberjack

The journald source (`projects/ant-lumberjack/journald.yaml`) keeps three kinds
of entries: typesofants services (`_SYSTEMD_SLICE=typesofants.slice`), the
kernel's (`_TRANSPORT=kernel`), and any unit's at `info` or worse (`PRIORITY` 0
to 6), like a failed logrotate or systemd starting `apt-daily-upgrade.service`,
which says what else ran when a host slowed. Only `debug` is left out. Vector
applies `include_matches` itself, keeping an entry when any one field matches,
and runs journalctl without match arguments: it reads the whole journal either
way, so the kernel's lines cost no extra reading and share the source's saved
cursor. Boot messages are in the journal before ant-lumberjack starts, and
`current_boot_only: false` keeps them.

The `labeled` transform (`vector.yaml.ctmpl`) tells a service's line, from a
container or in the slice, from the host's own:

| Label   | Service line                 | Host line                                                                         |
| ------- | ---------------------------- | --------------------------------------------------------------------------------- |
| `app`   | unit or container name       | `kernel`, the unit's name (`logrotate`), or a scope's program (`systemd`, `sudo`) |
| `level` | the level its format writes  | journald's `PRIORITY`: 0-3 error, 4 warn, 5-6 info, 7 debug                       |
| `role`  | the service's role in Consul | `host`                                                                            |

A service line's level is read from whichever format it's in: tracing's, ours
and headscale's after the timestamp, Postgres's, nginx's error log's, Next.js's
cross, logfmt's `level=`, JSON's `"level"` and Consul's `[ERROR]`, each spelling
mapped to `error`, `warn`, `info`, `debug` or `trace`; a line in none of them is
`unknown`.

A line at error that is normal, and says nothing is wrong, is `warn`, so no
error counter or alert sees it:

- A database's own lines as it shuts down or starts, every deploy's: Postgres's
  "terminating connection due to administrator command", "the database system
  is shutting down" or "starting up", and "terminating logical replication
  worker".
- ant-data-silo losing a source that restarts: "could not connect to the
  publisher" and "could not send end-of-streaming message to primary".
  `ant-data-silo.replication.subscriber_disconnected` alerts on one that lasts.
- A caller hanging up on a query, like a closed Grafana panel or a log query
  that already has its lines: Go programs' "context canceled", and Loki's
  querier's "error notifying scheduler about finished query" with `err=EOF`. A
  query that times out ("context deadline exceeded") stays an error.
- `apt-daily` and `apt-daily-upgrade`'s "Timeout occurred while waiting for
  network connectivity.", on most runs: their units ignore that wait failing
  (`ExecStartPre=-`) and run apt anyway.
- sshd's errors before anyone logs in, from the internet's scanners on the
  router's 13xxx forwards: `kex_exchange_identification`, "beginning
  MaxStartups throttling", "Protocol major versions differ", and any line
  ending `[preauth]`. A login it lets in counts in
  `ant_lumberjack_ssh_logins_total`, which `host.ssh.unknown_key` alerts on.
  sshd's errors in a logged-in session stay errors.

ant-measuring-the-database failing to reach a restarting database stays an
error, like `database.down`: a database restarting too often should page.

A scope's lines are named after their program, journald's `SYSLOG_IDENTIFIER`:
systemd's own, in `init.scope`, are `systemd`, and a login's, in
`session-1234.scope`, are `sshd` or `sudo`, where each login's scope would be a
new `app` every time.

`roles.yaml.ctmpl` looks up a service's role and leaves `host` alone. `host` is
a value of the `role` label only, not a `Role` in Consul. The `labeled_{role}`
filters list dev, beta, prod and infra, so host lines reach ant-sawmill and
never a project's log metrics. `infra` keeps meaning our own global
infrastructure services.

`roles.yaml.ctmpl` also counts every line at `error`, the host's and every
service's, as `ant_lumberjack_log_errors_total{service, role}`: a host line's
`service` is its `app`, like `kernel` or `logrotate`, and its `role` is `host`.
Each host's ant-lumberjack is its own Prometheus target, so `instance` names the
host.

It counts every SSH login sshd lets in, its `Accepted` lines from `ssh.service`,
as `ant_lumberjack_ssh_logins_total{user, method, key}`: `key` is the key's
SHA256 fingerprint, or `none` for a login by password or keyboard.

### Reading

```
ah tool logs kernel:host --host antworker005 --grep 'BTRFS|mmc'
ah tool logs logrotate:host --host antworker005
ah tool logs systemd:host --host antworker003 --grep 'apt-daily'
ah tool logs kernel:host --level error --since 7d --stats --by host
```

The Grafana dashboard `log/host` reads `{role="host"}`, by host and app. The ops
dashboard's Hosts section has a "Disk errors" table, btrfs's error counts above
zero, and a "Kernel errors" panel per host, from
`ant_lumberjack_log_errors_total{service="kernel"}`.

### Alerting: ant-monitor

In the `hosts` group of `projects/ant-monitor/alerts.yaml`:

- **`host.disk_errors`** (critical):
  `increase(node_btrfs_device_errors_total[1h]) > 0`. btrfs keeps its error
  counters on disk, across reboots, so only new errors alert: a disk with old
  ones doesn't alert forever.
- **`host.log.errors`** (critical): any line at `error` with `role="host"` in
  the last 10 minutes, per host and `service`, a counter's first one included,
  firing until an hour after the last one so errors minutes apart are one
  alert. It covers what has no counter of its own: SD card timeouts, I/O errors on
  other filesystems, the OOM killer, and the host's units' errors.
- **`host.ssh.unknown_key`** (critical): an SSH login in the last 10 minutes by
  any key but the laptop's, or by none, per host, user, method and key, the
  first one included. Every host authorizes only that key and no passwords
  (`images/hosts.describe.json`'s `sshd`), so one means a host's
  `authorized_keys` or sshd changed. The rule is the only place the key is
  named.

### Tests

- `projects/ant-lumberjack/tests/labeled.test.yaml`, run by `tests/run.sh`
  against the rendered `vector.yaml` and a `roles.yaml` that consul-template
  renders from a throwaway Consul agent with one service on it.
- `projects/ant-lumberjack/tests/journald.sh`, also run by `tests/run.sh`: the
  Vector that deploys reads a journal that `systemd-journal-remote` writes from
  hand-made entries, in an Ubuntu 22.04 container, through `journald.yaml` with
  only `since_now` off and the journal's directory set. Unit lines at info and
  warning are kept, debug lines only from the kernel and typesofants.slice.
- `projects/ant-monitor/alerts.test.yaml`: growing btrfs errors alert, a count
  that doesn't grow doesn't, the host's error lines alert, and an SSH login by
  another key or a password alerts while the laptop's doesn't.

## Later

- **hisbaan01 and alex01** hold archive shards and run neither ant-lumberjack
  nor ant-worker-node-metrics-exporter, so none of this reaches them.
- **Crashes that never reach disk** (a panic, a hard hang) leave nothing in the
  journal. netconsole sends kernel messages over UDP as they're written, and a
  Vector `socket` source could take them.
- **SD card wear** has no counter in node_exporter. The card's own life-time
  estimate (`mmc extcsd read`) could be a textfile collector.
