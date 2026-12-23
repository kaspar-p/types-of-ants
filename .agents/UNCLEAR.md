# Unclear items

Things the agent can't find out from the repo: production data (each a candidate
for an MCP tool or another way of getting access), and open questions about the
system. Facts go in `DESIGN.md` instead.

## Production state

- [ ] Logs from past `ant-backing-it-up` runs: do backups succeed, and how long
      do they take?
- [ ] Which host is `ant-backing-it-up` running on right now? Was the old
      instance on `antworker001` deactivated, as `docs/moving-a-project.md`
      describes?
- [ ] Is the old instance's persistence directory still on `antworker001`, and
      what's in it?
- [ ] antworker008 and 009 (x86 image): systemd version and credential support,
      docker setup, and effective sshd settings: `ah system probe 008 009`. The
      amd64 autoinstall sets `ssh: allow-pw: true`.
- [ ] On hosts other than antworker001, does anything run docker as `ant` (cron
      jobs, hand-made units)? This decides whether `ant` can leave the `docker`
      group.
- [ ] Do the hosts have a TPM? This decides what `LoadCredentialEncrypted=`
      would protect.
- [ ] Does every antworker's journal survive a reboot, like antworker006's
      (`journalctl --list-boots` lists past boots, `journald.conf` sets no
      `Storage=`)? The hosts share an image, so likely. A volatile one loses
      kernel messages not yet shipped on a crash or reboot
      (docs/design/2026-12-06-kernel-logs.md).
- [ ] Lines per day at `err` or worse outside `typesofants.slice`:
      `journalctl -p 3 --since -1d | wc -l`.
- [ ] Is antworker005's SD card still corrupting? Its btrfs corruption count
      rose from 20 to 347 between 2026-11-30 and 2026-12-06, and the card was
      not replaced: `node_btrfs_device_errors_total{type="corruption"}`.
- [ ] What corrupted antworker006's btrfs, and is it still growing?
      `sudo btrfs device stats /` and a scrub (`sudo btrfs scrub start -B /`)
      would say which files.
- [ ] Why did `logrotate.service` fail on antworker005
      (`journalctl -u logrotate -n 30`)?
- [ ] Do antworker008 and 009 (x86) allow what docs/design/2026-12-22-egress.md
      needs: cgroup eBPF, the BPF JIT, cgroup v2, tracefs's
      `cgroup:cgroup_mkdir`, no lockdown refusing BPF? `ah system probe 008 009`
      records it in `images/hosts.describe.json`; 001 to 007 allow all of it.
- [ ] Is snapd meant to upgrade Docker on its own? On 2026-12-22, 002 ran the
      docker snap's revision 3619 (29.8.0) and 001, 003 to 007 revision 3678
      (29.10.0), with no deploy between (`images/hosts.describe.json`,
      `docker.snap`).
- [ ] What does tailscaled on a host connect to outside the LAN and the tailnet,
      today? In particular, does it ever reach Tailscale's own DERP servers
      through its built-in bootstrap DNS fallback (Go package
      `tailscale.com/net/dnsfallback`), and is there a way to turn that off?
- [ ] Does the `performance` cpufreq governor (or a higher `scaling_min_freq`,
      or disabling the 16ms `cpu-sleep-0` idle state) remove the slowdown of
      work arriving after idle on the Cortex-A53 hosts? On 2026-12-23 a ~1.7ms
      CPU burst took 6.9ms p50 / 17.7ms p90 when spaced 300ms apart on 001 and
      006 under `schedutil` (cores read 100-250MHz at wake), and a Postgres
      query on 006 2.4ms back to back but 11ms p50 / 28ms p90 spaced.
      `ah system probe --test performance_approximately.cpu` measures all
      three in `images/hosts.describe.json`.
- [ ] Does the router support UPnP or NAT-PMP, and is it on? It decides how
      often tailnet connections from outside go direct instead of through the
      DERP.

## Stored data

- [ ] What's currently in the `b-typesofants` bucket under
      `ant-backing-it-up/backups/`: how many objects, how big, how old? The
      first rotation run would delete everything outside the retention set.
- [ ] How many objects do ant-archive buckets hold? This decides whether
      `list_objects` needs pagination.
- [ ] Are there still backups in `ant-fs`, and in the `ant-backing-it-up-db`
      table, that aren't in ant-archive?
- [ ] Free and used capacity on each ant-archive storage node.

## Usage

- [ ] Access logs for `GET /backups` on `ant-backing-it-up`: did anything still
      call it before it was removed?
- [ ] Which clients call ant-archive, and which endpoints do they use?
- [ ] Consul logs or incidents behind adding `server_rejoin_age_max = "1440h"`.

## Open questions about the system

- [ ] When is a trait with an in-memory fake enough, and when is a real-service
      integration test required?
- [ ] What backs up headscale's state (ant-switchboard's `db.sqlite` and its
      Noise and DERP keys)? ant-backing-it-up only dumps Postgres, through a
      database's hand. Lost, every node registers again: hosts with
      `tailscale up --force-reauth` and a new key, the laptop by logging in.
- [ ] What leaks vmap_area structs on antworker003 (8.7M of them, 561 MB of
      SUnreclaim, while VmallocUsed is 40 MB) and antworker006 (273 MB), and
      not the others? 003 grew about 5 MB/h around the clock from Dec 4 07:00
      to Dec 11 19:00 UTC, then stopped; 006 grows in bursts (Dec 22 16:00 and
      20:00, Dec 23 16:00). Fork rate doesn't match (002 forks as often as 006).
      /proc/vmallocinfo on 003 lists ~1000 mappings, so the 8.7M objects aren't
      mappings. ant-worker-ebpf-exporter's stacks say the line is mostly zswap's:
      zswap_frontswap_store's entries and z3fold's, from kswapd, merged into it.
      003 holds 8.77M objects with 148 MB swapped (~36k pages), 006 4.33M with
      478 MB. Does /sys/kernel/debug/zswap/stored_pages match the swapped pages
      while the objects don't, a zswap or z3fold leak, and does
      /sys/module/zswap/parameters/zpool say z3fold?
