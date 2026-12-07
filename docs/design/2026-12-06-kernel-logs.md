# Kernel and host logs

Issue #3260. A host's kernel messages, like a disk's checksum errors, and the
errors of the OS's own units are found from a laptop with one `ah` command, and
a disk that starts failing raises an alert before anyone reads a log.

## How it works

### Shipping: ant-lumberjack

The journald source (`projects/ant-lumberjack/journald.yaml`) keeps three kinds
of entries: typesofants services (`_SYSTEMD_SLICE=typesofants.slice`), the
kernel's (`_TRANSPORT=kernel`), and any unit's at `err` or worse
(`PRIORITY` 0 to 3), like a failed logrotate. Vector applies `include_matches`
itself, keeping an entry when any one field matches, and runs journalctl
without match arguments: it reads the whole journal either way, so the kernel's
lines cost no extra reading and share the source's saved cursor. Boot messages
are in the journal before ant-lumberjack starts, and `current_boot_only: false`
keeps them.

The `labeled` transform (`vector.yaml.ctmpl`) tells a service's line, from a
container or in the slice, from the host's own:

| Label   | Service line                    | Host line                                                   |
| ------- | ------------------------------- | ----------------------------------------------------------- |
| `app`   | unit or container name          | `kernel`, or the unit's name (`logrotate`)                  |
| `level` | tracing's line prefix           | journald's `PRIORITY`: 0-3 error, 4 warn, 5-6 info, 7 debug |
| `role`  | the service's role in Consul    | `host`                                                      |

`roles.yaml.ctmpl` looks up a service's role and leaves `host` alone. `host` is
a value of the `role` label only, not a `Role` in Consul. The `labeled_{role}`
filters list dev, beta, prod and infra, so host lines reach ant-sawmill and
never a project's log metrics. `infra` keeps meaning our own global
infrastructure services.

`vector.yaml.ctmpl` also counts kernel lines at `error`, as
`ant_lumberjack_kernel_errors_total`. Each host's ant-lumberjack is its own
Prometheus target, so `instance` names the host.

### Reading

```
ah tool logs kernel:host --host antworker005 --grep 'BTRFS|mmc'
ah tool logs logrotate:host --host antworker005
ah tool logs kernel:host --level error --since 7d --stats --by host
```

The Grafana dashboard `log/host` reads `{role="host"}`, by host and app. The ops
dashboard's Hosts section has a "Disk errors" table, btrfs's error counts above
zero, and a "Kernel errors" panel per host.

### Alerting: ant-monitor

In the `hosts` group of `projects/ant-monitor/alerts.yaml`:

- **`host.disk_errors`** (critical):
  `increase(node_btrfs_device_errors_total[1h]) > 0`. btrfs keeps its error
  counters on disk, across reboots, so only new errors alert: a disk with old
  ones doesn't alert forever.
- **`host.kernel_errors`** (warning):
  `increase(ant_lumberjack_kernel_errors_total[1h]) > 0`. It covers what has no
  counter of its own: SD card timeouts, I/O errors on other filesystems, the OOM
  killer.

### Tests

- `projects/ant-lumberjack/tests/labeled.test.yaml`, run by `tests/run.sh`
  against the rendered `vector.yaml` and a `roles.yaml` that consul-template
  renders from a throwaway Consul agent with one service on it.
- `projects/ant-monitor/alerts.test.yaml`: growing btrfs errors alert, a count
  that doesn't grow doesn't, and kernel error lines alert.

## Later

- **The `host.kernel_errors` threshold** is any error in an hour. It is tuned
  once the hosts' baseline of kernel errors is known.
- **hisbaan01 and alex01** hold archive shards and run neither ant-lumberjack
  nor ant-worker-node-metrics-exporter, so none of this reaches them.
- **Crashes that never reach disk** (a panic, a hard hang) leave nothing in the
  journal. netconsole sends kernel messages over UDP as they're written, and a
  Vector `socket` source could take them.
- **SD card wear** has no counter in node_exporter. The card's own life-time
  estimate (`mmc extcsd read`) could be a textfile collector.
