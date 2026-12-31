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
- [ ] Are antworker008 and 009 up at all? services.json places infrastructure
      on them, but on 2026-12-28 neither was a Consul member
      (`ah tool cluster members`), neither had an ant-host-agent instance
      (`ah curl ... --host antworker008`), and images/hosts.describe.json has
      no entry for them.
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
- [ ] What's in antworker005's corrupt blocks besides `/var/log/syslog.1` (5.07
      GB, rotated 2026-10-25, inode 11346415)? Every corruption since 2026-12-06
      is a csum failure in it, about 4 a week at Sunday 00:49 UTC, 355 by
      2026-12-20: logrotate reads it to compress it, fails, and so
      `/var/log/syslog` has grown to 24.7 GB unrotated (`/var/log` 33 GB). The
      Dec 4-5 burst of 300 isn't attributed. `sudo btrfs scrub start -B /` would
      list every bad file.
- [ ] What corrupted antworker006's btrfs? Its count has stayed at 66 since
      2026-11-26 (`node_btrfs_device_errors_total{type="corruption"}`); a scrub
      would say which files. It holds prod's ant-data-farm and ant-archive-db,
      whose Postgres data checksums are off, so btrfs's are their only check.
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
      `ah system probe --test performance_approximately.cpu` measures all three
      in `images/hosts.describe.json`.
- [ ] Does the router support UPnP or NAT-PMP, and is it on? It decides how
      often tailnet connections from outside go direct instead of through the
      DERP.
- [ ] Will the router forward 80 and 443 to a LAN address no DHCP lease holds,
      and follow it when it moves to another host's MAC on a gratuitous ARP? It
      decides whether two gateways can share a keepalived address
      (docs/design/2026-12-22-distributed-projects.md, step 3).
- [ ] How much memory each antworker has free under its normal load, and at its
      peaks: `node_memory_MemAvailable_bytes` over a week. It decides which
      hosts can take a second ant-looking-pretty, ant-on-the-web, Postgres or
      Prometheus.
- [ ] Does the headscale ant-switchboard runs fail clients over between two
      subnet routers advertising the same route?
- [ ] Why did antworker001 to 005 and 007 all boot at 05:33 UTC on 2026-12-25,
      within seconds of each other, while 006 kept its boot from 2026-12-23
      23:49? Not a power cut, since 006 stayed up. Each host has had a pending
      `libc6` reboot (`/var/run/reboot-required`) since unattended-upgrades ran
      right after.
- [ ] Does Ubuntu's generic arm64 kernel (`linux-image-generic-hwe-22.04`, 6.8)
      boot an AML-S905X-CC with the u-boot and device tree it has now, with
      ethernet, the SD card, zswap and cgroup eBPF working? grub.cfg passes no
      `devicetree`, so the kernel uses whatever u-boot hands it.
- [ ] Is a host's u-boot on the SD card or in SPI flash, and does a new kernel
      or a 24.04 userland ever need it changed?
- [ ] Do the hosts fall back to the last kernel when a new one doesn't boot?
      GRUB's timeout is 0 and hidden, and nothing sets `GRUB_DEFAULT=saved` or a
      boot counter, so likely not: someone would have to reflash or edit the SD
      card.

- [ ] Does prod's ant-zookeeper deploy with the repository's
      `projects/ant-zookeeper/dev-fs/dev-fs/envs/{prod,beta}.build.cfg`, or a
      copy on its host? ant-on-the-web now requires `ANT_ON_THE_WEB_MAILJET_URL`
      and ant-who-tweets `ANT_WHO_TWEETS_TWITTER_URL`, added there as
      `ANT_ON_THE_WEB_TWILIO_URL` was; a host copy without them stops both at
      start.
- [ ] Is anything left in prod's `certs-db/` from acme-lib (`*.crt.age`,
      `*.key.age`)? ant-zookeeper now reads only `acme-account.json.age`, so
      they're unused and can go.

- [ ] What does antworker005's receipt printer (USB 0483:070b) do when it's out
      of paper: refuse, report it in `RollPaperSensor` status, or take the job
      and print it when a roll goes in?
      docs/design/2026-12-29-printed-secrets.md depends on it.

## Stored data

- [ ] What's currently in the `b-typesofants` bucket under
      `ant-backing-it-up/backups/`: how many objects, how big, how old? The
      first rotation run would delete everything outside the retention set.
- [ ] How many objects do ant-archive buckets hold? This decides whether
      `list_objects` needs pagination.
- [ ] Free and used capacity on each ant-archive storage node.

## Usage

- [ ] Access logs for `GET /backups` on `ant-backing-it-up`: did anything still
      call it before it was removed?
- [ ] Which clients call ant-archive, and which endpoints do they use?
- [ ] Consul logs or incidents behind adding `server_rejoin_age_max = "1440h"`.

## Open questions about the system

- [ ] Does building an unchanged Docker project twice on the machine that builds
      deploys give the same image ID? Compose recreates a container only when
      its image ID or config changes, so a database whose image ID changes on
      every build is restarted on every deploy. The classic builder stamps
      `created` and COPY keeps file mtimes, so only a cache hit keeps it.

- [ ] Was the root replaced after ant-host-agent switched to mutual TLS
      (docs/design/2026-12-13-mtls.md, Rollout)? Its first key reached
      antworker004 over plaintext. `ant_tls_roots{fingerprint}` and the issue
      date of `notary_root_certificate` would say.
- [ ] Is there a `TLS` row in Grafana's `ops` dashboard? Dashboards live only
      in Grafana, so the repository can't say (`ah tool ant-monitor`).

- [ ] How does a new host bootstrap once Consul's internal RPC requires mutual
      TLS (`verify_incoming` on `internal_rpc`, servers named
      `server.typesofants.consul`)? The host's Consul client would need a
      certificate to reach the servers, and its ant-notary-agent finds
      ant-notary through that Consul, so neither can start first. Consul's
      HTTPS API went first without it (2026-12-29); RPC and gossip stay as
      they are until this is answered.

- [ ] Does ant-zookeeper's persist dir hold any per-project
      `{project}.{env}.build.cfg` in beta or prod, and what's in them?
      `env_variables` reads one after the global build.cfg, but the repository
      holds only the test fixture's, so nothing shows whether a deploy depends
      on one.

- [ ] When is a trait with an in-memory fake enough, and when is a real-service
      integration test required?
- [ ] What backs up headscale's state (ant-switchboard's `db.sqlite` and its
      Noise and DERP keys)? ant-backing-it-up only dumps Postgres, through a
      database's hand. Lost, every node registers again with a new key: a
      host's `tailscaled.state` removed from ant-tunneler's `PERSIST_DIR`, so
      tailscaled logs in with its config's key as it starts, and the laptop
      the same way under `/Library/Tailscale`.
- [ ] Do the hosts keep time across a power loss (a battery-backed RTC), or boot
      at a wrong time until systemd-timesyncd syncs? `ah system probe` records
      the sync service, not this. It decides how long a host refuses handshakes
      after boot (docs/design/2026-12-13-mtls.md, Failure modes).
- [ ] What does an ECDSA P-256 TLS handshake cost on the hosts' Cortex-A53s,
      with rustls and with nginx? Measured on one host before the mTLS rollout's
      first step.
- [ ] Does Grafana's `POST /api/admin/provisioning/datasources/reload` make a
      datasource present a renewed client certificate on its next query, or does
      Grafana keep a cached HTTP client? `$__file{}` is expanded at each
      provisioning load (`pkg/services/provisioning/values/values.go`); the
      client cache wasn't read.
- [ ] How do alex01's, hisbaan01's and greg01's owners get a new root when we
      replace it, between it reaching the bundle and it signing?
- [ ] With nginx requiring a client certificate on the internal domains only,
      does a browser reusing an HTTP/2 connection from typesofants.org (same
      wildcard certificate) for ant-monitor-fe.typesofants.org get a 421, and
      does it retry on a new connection?
- [ ] Do alex01's, hisbaan01's and greg01's TLS fronts terminate TLS themselves,
      and can their owners verify a client certificate against our roots there,
      or pass the connection through to the container?
- [ ] Why did `page_returns_200_reusing_backend_connections_seconds_later` take
      66 s and open a new backend connection once, on 2026-12-23, with the
      frontend calling ant-on-the-web over node:http? Not seen again in 11 runs
      of the suite. A connection dropped mid-answer rejects at once, so it isn't
      that.
- [ ] Why is ant-data-farm's `typesofants` database 1.0 GB on prod
      (antworker006) and 21 MB on beta, on 2026-12-24
      (`pg_database_size_bytes`)? Which tables hold it, and is it live rows or
      bloat? It sizes any copy for analytics (CDC) and its initial snapshot.
- [ ] Does the SendGrid account behind kasparpoland.com's `/api/ant-newsletter`
      (kaspar-p/personal-website) still exist, and did its contact list get
      signups after the 2023-12-31 export in
      `projects/ant-using-email/data/emails.csv`? The static site posted signups
      there until it went offline on 2026-02-28, and none of the export's 26
      addresses are in ant-data-farm (migrations, or the prod dumps of
      2025-10-19 and 2026-03-19). The dashboard says the free trial has ended,
      its API key in personal-website's `.env.local` gets 401, and the v2 API is
      gone (404).
- [ ] Does ant-data-silo fit on antworker003? Over the day before 2026-12-24 its
      available memory never went below 586 MiB of 1947 (node exporter), and `/`
      had 95 GiB free. The silo adds a Postgres and its hand, holding a mirror
      of every prod database; how much it uses under prod's load is unknown
      until it runs.
- [ ] Where are the hosts physically? ant-archive-db runs only on antworker006
      and ant-archive-storage on three hosts. If they share a building, nothing
      in the fleet survives losing that site.
- [ ] Is ant-zookeeper's secrets-db, which holds `ant_archive_kek`, kept
      somewhere ant-archive doesn't depend on? `secrets/` has a plaintext export
      of 2026-12-22. How it's kept and refreshed isn't in the repo.
- [ ] Do hosts still keep installations from 2026-06-27 to 2026-11-26 with a
      `secrets/` directory in them? ant-zookeeper's artifacts carried every
      secret in plaintext then (135 of `services-db/`'s 460 tarballs on
      2026-12-26, file names only), and ant-host-agent unpacks each version to
      `~/service/<service_id>/<version>/` and its tarball to its archive
      directory. Its eviction (`eviction.rs`) removes all but a few with their
      archives, so it turns on whether every host had enough deploys of each
      service since; friends' hosts are updated by hand. Nothing lists a host's
      old installations.
- [ ] Why did ant-data-farm's backups stop between 2026-12-16 and 2026-12-21?
      `ant_backing_it_up_last_backup_timestamp_seconds` stayed at 1797404944 the
      whole time, and ant-archive-db's size stayed flat at 106895027 bytes.
- [ ] Why does prod's secrets-db hold no
      `hosts/antworker005/ant_archive_storage_auth` when antworker005 runs prod
      ant-archive-storage, while antworker000, 001, 004, 006 and 007, which
      don't, each hold one? (ant-zookeeper's
      `dev-fs/dev-fs/secrets-db/prod/hosts/`, file names only, 2026-12-24.)
- [ ] What cut the power to antworker001, 002, 003, 004, 005 and 007 at
      2026-12-25 05:33 UTC, while antworker006 stayed up? All six booted within
      4 seconds (`node_boot_time_seconds` 1798176834 to 1798176838, 05:33:54 to
      05:33:58), with no shutdown record before it in antworker003's wtmp
      (`last -x`) and btrfs replaying its tree log on mount: a power loss or
      reset, not a crash of one host. Each had been scraped normally every 15
      seconds until 05:33. Do the six share a power strip, USB hub or switch
      that antworker006 isn't on, and is there a UPS?
- [ ] What froze ant-zookeeper for 100, 357 and 862 seconds at a time on
      2026-12-26, while it replicated ant-notary-db? Everything stopped at
      once: its log lines, its jobs' heartbeats, and the upload ant-host-agent
      was receiving. It logs to stdout as well as its file, and stdout was a
      terminal (ttys007); a write to a terminal that stops reading blocks the
      thread writing it. Or reqwest: on this laptop `reqwest::Client::new()`
      took 66 to 78 seconds in a test, every time, and 5 ms with `.no_proxy()`,
      while `scutil --proxy` answers at once. Building a client reads macOS's
      proxy settings synchronously, on the async thread that builds it, and
      `AntHostAgentClient::new` builds one for each step. Why does that lookup
      take a minute, and only in Rust's?
