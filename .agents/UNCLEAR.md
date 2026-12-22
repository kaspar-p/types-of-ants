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
- [ ] antworker008 and 009 (x86 image): systemd version and credential support
      (`scripts/probe-systemd.sh`), docker setup (`scripts/probe-dockerd.sh`),
      and effective sshd settings. The amd64 autoinstall sets
      `ssh: allow-pw: true`.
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
- [ ] What corrupted antworker006's btrfs, and is it still growing?
      `sudo btrfs device stats /` and a scrub (`sudo btrfs scrub start -B /`)
      would say which files.
- [ ] Why did `logrotate.service` fail on antworker005
      (`journalctl -u logrotate -n 30`)?
- [ ] Do the hosts' kernels allow cgroup eBPF
      (docs/design/2026-12-22-egress.md)?
      `grep -E 'CONFIG_CGROUP_BPF|CONFIG_BPF_SYSCALL' /boot/config-$(uname -r)`
      on an arm host (vendor 6.1 kernel) and an x86 one, and
      `stat -fc %T /sys/fs/cgroup` says `cgroup2fs`.
- [ ] Is the BPF JIT on (`sysctl net.core.bpf_jit_enable`, 1 or JIT always on)?
      Interpreted, the egress program costs several times more per packet.
- [ ] Where does snap's dockerd put a container's cgroup:
      `system.slice/docker-<id>.scope` or `docker/<id>`?
      `cat /proc/$(docker inspect -f '{{.State.Pid}}' ant-gateway)/cgroup`.
- [ ] What does tailscaled on a host connect to outside the LAN and the tailnet,
      today? In particular, does it ever reach Tailscale's own DERP servers
      through its built-in bootstrap DNS fallback (Go package
      `tailscale.com/net/dnsfallback`), and is there a way to turn that off?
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
