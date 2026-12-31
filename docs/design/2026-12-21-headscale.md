# Headscale

The laptop reaches every host from anywhere, over a WireGuard network
coordinated by our own headscale on antworker007. `ah tool`, `ah curl`,
`ah deploy` and SSH work the same off the LAN as on it.

## Today

- The router, at `192.168.1.1`, forwards `130NN` to port 22 on `antworkerNNN`,
  both TCP and UDP (`docs/libre-notes.md`). SSH is the only way into the LAN
  from outside.
- The LAN is `192.168.1.0/24`. `<host>.hosts.typesofants.org` resolves,
  publicly, to the host's LAN address. Every name on the fleet path is one of
  these, or a CNAME to one:
  - `ah tool logs`, `metrics` and `ant-monitor` call
    `https://ant-sawmill.typesofants.org`, `ant-monitor` and `ant-monitor-fe`
    (`anthill/src/cmd/tool/mod.rs`, `prod_url`). Each is a CNAME to
    `_gateway.typesofants.org`, then to antworker001.
  - `ah tool cluster` calls Consul's HTTP API on 3245 at the retry-join hosts in
    `prod.build.cfg` (`anthill/src/cmd/tool/cluster.rs`, `Consul::find`).
  - ant-zookeeper calls ant-host-agent, ant-gateway-config and Consul at
    `<host>.hosts.typesofants.org` (`ant_library::services::host_address`).
- The router does NAT loopback: a host on the LAN reaches the public IP's
  forwarded ports.
- `ah curl` asks a Consul server's API over mutual TLS at
  `<host>.hosts.typesofants.org` (`anthill/src/cmd/tool/cluster.rs`,
  `Consul::find`). The laptop isn't a member of the cluster.
- ant-naming-domains runs ddclient, which keeps `ip.typesofants.org` and
  `prod-v2.typesofants.org` on the home's public IP (`prod.build.cfg`,
  `ANT_NAMING_DOMAINS_FQDN`).
- ant-gateway listens on 80 and 443 (`ant-gateway/nginx.conf`).
- ant-zookeeper renews one certificate for `typesofants.org`,
  `*.typesofants.org` and `*.beta.typesofants.org` (`routes/cert.rs`,
  `GATEWAY_CERTIFICATE_DOMAINS`). Hourly it checks whether the certificate has
  under 60 days left and, at most once a day, renews it with a DNS challenge.
  The result is written as the `tls_cert` and `tls_key` secrets of prod and
  beta. Nothing pushes them: a deploy of a project whose anthill.json lists both
  secrets puts them on its host.
- ant-just-checking-in probes each public URL. ant-monitor's `site.down` alerts
  when a probe fails, and `cert.expiring` when a certificate has under 7 days
  left (`ant-monitor/prometheus.yml.ctmpl`, `alerts.yaml`).
- ant-backing-it-up backs up Postgres databases only, each through its hand's
  `pg_dump`.
- The secrets doc's P0 plans a hand-made WireGuard network: the laptop and every
  host as peers, sshd and ant-host-agent listening only on it.

## Problems

- Away from home, every fleet name resolves to an address the laptop can't route
  to. `ah tool`, `ah curl` and `ah deploy` all fail; only SSH works.
- A Consul agent on the laptop off the LAN advertises an address the servers
  can't reach, so it never joins.
- The SSH ports are open to the internet, one per host, and each new host needs
  a new forward.

## Design

### Pieces

| Piece                         | Where           | What it does                                                                             |
| ----------------------------- | --------------- | ---------------------------------------------------------------------------------------- |
| headscale                     | antworker007    | Coordination server: registers nodes, hands out keys, addresses, routes and the policy   |
| headscale's embedded DERP     | antworker007    | Relays traffic when a direct connection fails, and helps set up direct connections       |
| tailscaled                    | every antworker | Puts the host on the tailnet, so it can dial the laptop back                             |
| subnet route `192.168.1.0/24` | antworker007    | Makes the LAN, and so every existing name, reachable from the tailnet                    |
| Homebrew's tailscaled         | the laptop      | Under the launchd daemon `ah dev ant-tunneler` installs; joins headscale, accepts routes |

Two projects, following ant-lumberjack's pattern for a third-party binary: the
Makefile downloads a pinned release for each host's architecture, checks it was
built for that machine, and copies it with its config into the build output.

- **`ant-switchboard`** is headscale 0.29.9, on antworker007 only, in
  `services.json`. Its state (SQLite, the Noise and DERP private keys headscale
  makes on first start) is in its `PERSIST_DIR`.
- **`ant-tunneler`** is tailscaled 1.106.6, on every antworker that runs
  ant-lumberjack, in `services.json`. On antworker007 it also advertises the
  subnet route, from its `additional_vars`:
  `ANT_TUNNELER_ADVERTISE_ROUTES="192.168.1.0/24"`, with IP forwarding on.
- tailscaled takes every setting from a config file it reads as it starts
  (`--config`, format `alpha0`, `ipn/conf.go`): `run.sh` writes
  `$PERSIST_DIR/tailscaled.json` and execs tailscaled, so tailscaled is the
  unit's program and shuts down all the way when systemd stops it.
  tailscaled refuses a key or version it doesn't know, so a typo or a
  Tailscale upgrade that changes the format stops it, and the tests, rather
  than dropping a setting.

### Names and ports

- `ANT_SWITCHBOARD_URL` in `prod.build.cfg` is
  `https://headscale.typesofants.org:3267`. ant-switchboard serves it as
  headscale's `server_url`, and ant-tunneler logs in to it. Every client stores
  this URL, so it never changes.
- `headscale.typesofants.org` is a DNS-only (not proxied) CNAME to
  `ip.typesofants.org`, so ddclient keeps it current with no change.
- headscale serves HTTPS on ant-switchboard's `primary` port, 3267, forwarded
  from the router to antworker007, not through ant-gateway. The embedded DERP
  serves on the same port. Its `metrics` port, 3276, is on the LAN only.
- The router also forwards UDP 3478 (STUN) to antworker007 for the DERP. Without
  it, clients outside the LAN can't learn their public address, and connect only
  through the relay.
- Hosts keep using `<host>.hosts.typesofants.org`. With the subnet route those
  names work on the tailnet, so no code changes its URLs. MagicDNS is off
  (`dns.magic_dns: false`), and hosts' configs have `acceptDNS: false`, so tailscaled
  leaves every resolver alone.

### No Tailscale at runtime

Nothing at runtime depends on Tailscale the company or its servers.

- The DERP map is headscale's embedded region alone (`derp.urls: []`). With
  Tailscale's map listed, headscale fetches it at start and refuses to start
  without it.
- tailscaled runs with `--no-logs-no-support`: otherwise it sends its logs to
  Tailscale, even with our own coordination server. headscale also tells every
  client not to (`logtail.enabled: false`), for clients started without the
  flag.
- ant-tunneler's config has `AutoUpdate: {Check: false, Apply: false}`, so
  tailscaled never asks Tailscale for a newer version. A host runs the version
  ant-tunneler deploys; a new one is a bump of `TAILSCALE_VERSION` in its
  Makefile, and headscale's of `HEADSCALE_VERSION`. headscale refuses clients
  older than 1.80.
- The laptop runs Homebrew's `tailscale`, the open-source tailscaled, under a
  launchd daemon `ah dev ant-tunneler` installs from
  `ant-tunneler/.anthill/tailscaled.plist`: `--no-logs-no-support` and
  `TS_NO_LOGS_NO_SUPPORT`, each enough alone, and a config like a host's, with
  updates off the same way.
  Homebrew's own `brew services` starts tailscaled with neither, so it isn't
  used. Tailscale's own Mac app is closed source; the Homebrew one has no menu
  bar.
- `pkgs.tailscale.com` and GitHub's releases are reached only by the builds,
  never at runtime.

What that costs:

- The embedded DERP on antworker007 is the only relay. antworker007 is already
  the only way into the LAN, as the subnet router, so it adds no new way to be
  cut off.
- A client on a network that blocks UDP, like some hotels, phones and offices,
  only reaches the tailnet through the relay, over TCP 3267. Where only 443 is
  open, it can't connect at all: 443 is ant-gateway's.
- The STUN forward, UDP 3478, is required: without it every connection from
  outside is relayed.
- Relayed traffic is bound by the home uplink.

### Certificate

The gateway's wildcard covers `headscale.typesofants.org`, so headscale serves
the same certificate. `ant-switchboard` lists `tls_cert` and `tls_key` in its
anthill.json, and `run.sh` points headscale's `tls_cert_path` and `tls_key_path`
at them. It installs a renewed certificate the way ant-gateway does: on its next
deploy. ant-zookeeper renews with 60 days left, so both have 60 days to be
deployed. ant-monitor's Prometheus config has a probe job for
`https://headscale.typesofants.org:3267/health`, a copy of the `typesofants.org`
one, IPv4 only since the name isn't proxied. So `site.down` and `cert.expiring`
cover headscale too. The probe runs from inside the LAN and reaches the public
IP through NAT loopback.

### Joining

- **Hosts** join with a single-use pre-auth key tagged `tag:host`, valid for a
  day. `ah tool tailnet join <host>` makes it and writes it as ant-tunneler's
  host-specific secret `headscale_preauth_key`. tailscaled reads it only on its
  first login; after that its state in `PERSIST_DIR` logs it in, at the same
  address, with the used key still shipped by every deploy. Hosts never expire
  (`node.expiry: 0`).
- **antworker007** gets `tag:router` too: `ah tool tailnet join` adds it for a
  host whose ant-tunneler sets `ANT_TUNNELER_ADVERTISE_ROUTES` in
  `services.json`. The policy auto-approves its `192.168.1.0/24` route for
  `tag:router`, so it needs no manual approval. Every host's config has
  `acceptRoutes: false`, so its LAN traffic stays on the LAN.
- **The laptop** joins like a host, as the headscale user `kasparlaptop`.
  `ah tool tailnet join kasparlaptop` writes its single-use key as the dev
  secret `secrets/dev/headscale_preauth_key.secret`, and `ah dev ant-tunneler`
  installs and loads tailscaled's launchd daemon with its config,
  `/Library/Tailscale/typesofants.json`: `ServerURL` `ANT_SWITCHBOARD_URL` from
  `prod.build.cfg`, `AuthKey` a copy of the secret beside it, readable by root
  alone, and `acceptRoutes: true`. tailscaled reads the key file at every
  start, even logged in, and macOS keeps a root daemon out of `~/Desktop`,
  where the repository is, so it reads the copy. `dev.sh` reinstalls them when
  the plist, the config or the key changes, and starts tailscaled again when
  it's logged out, which uses the key only as it starts. `join` refuses a user the policy
  doesn't name.

### Policy

`ant-switchboard/policy.json`, which headscale reads at start
(`policy.mode: file`). Default deny, then:

- The user `kasparlaptop` (the laptop) reaches `tag:host:*` and
  `192.168.1.0/24:*`.
- `tag:host` reaches `kasparlaptop` only on 13991 (TCP and UDP), the laptop
  Consul agent's gossip port.
- Nothing between hosts: they talk over the LAN.

The policy's `tests` block asserts these, and headscale runs it on every
`policy check`.

### The laptop's Consul agent

`dev.sh`'s `client` variant passes `-bind=$(tailscale ip -4)` when the
`tailscale` CLI is on the PATH and logged in, overriding `consul.hcl`'s
`bind_addr`, so the servers gossip back to the laptop's tailnet address. The
servers reach it over their own tailscaled. The laptop reaches the servers' LAN
addresses through the subnet route. Consul sends its RPCs to the servers from
its bind address, and the tailnet carries only packets from tailnet addresses:
`-advertise` alone leaves it bound to the laptop's private address.

### Consul stays on the LAN

`consul.hcl`'s `bind_addr` and `client_addr` are `{{ GetPrivateIP }}`, which
only considers interfaces carrying the default route. tailscaled adds routes for
the tailnet without moving the default route, unless the host uses an exit node,
which ours don't. So with tailscaled up, Consul still binds the LAN address, and
`consul.hcl` doesn't change.

### Not circular

- ant-zookeeper deploys both projects. It reaches hosts over the LAN, never the
  tailnet, so a broken headscale or tailscaled never stops the deploy that fixes
  it.
- From outside, a broken headscale cuts the laptop off. One SSH forward stays
  open (`13009`, to antworker009) as the way back in, until ant-zookeeper runs
  on a host and has a way in of its own.
- headscale and the DERP don't depend on ant-gateway. Its certificate comes from
  ant-zookeeper, which leaves 60 days to deploy it.
- With headscale down, nodes keep the connections and peers they have; nothing
  new joins, and a node whose address changes, like the laptop moving networks,
  can't tell its peers. With antworker007 down, the laptop can't reach the LAN
  at all, and the relay is gone.

### What it replaces

- The hand-made WireGuard network in the secrets doc's P0. Its source allowlist
  on ant-host-agent assumed the laptop's packets carry the laptop's own address.
  Through the subnet route they carry antworker007's. The mTLS doc already drops
  the source allowlist for client certificates. Until then, `ah` calls
  ant-host-agent at the host's tailnet address, which keeps the laptop's
  address.
- The `130NN` SSH forwards, except `13009`.

## Operations

### `ah tool tailnet`

It calls headscale's REST API at `ANT_SWITCHBOARD_URL`, the public address, so
it works from anywhere, the laptop on the tailnet or not.

| Command                          | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ah tool tailnet list`           | Every node: its name, tailnet address, tags or user, when it was last online, and its approved routes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `ah tool tailnet join <name>`    | Makes a single-use key, valid a day, for what joins as `<name>`, written as the secret ant-tunneler logs in with. A host in `services.json` gets it as `secrets-db/prod/hosts/<host>/headscale_preauth_key.secret.age`, encrypted, tagged `tag:host`, and `tag:router` when its ant-tunneler sets `ANT_TUNNELER_ADVERTISE_ROUTES`; ant-tunneler's next deploy there joins with it. A user the policy names, made if missing, gets it as `secrets/dev/headscale_preauth_key.secret`, and `ah dev ant-tunneler` joins this laptop with it. Refuses a host that runs no ant-tunneler, and a name that's neither or both |
| `ah tool tailnet remove <node>`  | Removes a node by name. It joins again only with a new key                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `ah tool tailnet rotate-api-key` | Makes a new API key, writes it as the secret, and only then expires every other key                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |

### The API key

`ah tool tailnet` authenticates with one API key, `ant_switchboard_api_key` in
prod's secrets-db, next to ant-monitor-fe's token. It's made to expire in 100
years: it's replaced when it may have leaked, never because it ran out. Exactly
one key works at a time: both ways of making one expire every other.

The API key only manages the tailnet. Losing it, or expiring it, cuts no
connection. The way in that needs no API key is headscale's own CLI over its
unix socket, which only root on antworker007 can open. ant-switchboard ships
`api-key.sh`, which uses it:

```
ssh antworker007 sudo /home/ant/service/ant-switchboard/current/api-key.sh \
  | ah tool secret create prod ant_switchboard_api_key --format text
```

It makes a key, prints it alone on stdout, and only then expires every other
key, so a print that fails expires nothing. It needs no environment: it finds
headscale's socket in the environment of the running `headscale serve` from its
own install. `api-key.sh --help` prints its documentation.

- **Once**, after ant-switchboard's first deploy: `api-key.sh`.
- **A key that still works**, replaced as routine or because it may have leaked:
  `ah tool tailnet rotate-api-key`.
- **`ah tool tailnet` answers 401**, the key expired or the secret lost:
  `api-key.sh`.

### What runs when

**Day to day**: nothing. The laptop's tailscaled stays logged in, and `ah tool`,
`ah curl` and `ssh <host>.hosts.typesofants.org` work from anywhere.

**A new laptop**:

1. On it, with the repository, its secrets-db and the Keychain item holding
   secrets-db's age identity, `brew install tailscale`.
2. `ah tool tailnet join kasparlaptop`, then `ah dev ant-tunneler`, within the
   day the key is valid.
3. `ah tool tailnet remove <the old laptop's name>`.

`ah dev` refuses to start without every secret ant-tunneler's anthill.json
lists. A laptop that's logged in needs no key, but the file has to exist; an
empty one does.

**A new host**:

1. Add it to `services.json`, with ant-tunneler, and to ant-zookeeper's hosts
   table, by a migration.
2. `ah tool tailnet join <host>`.
3. Deploy it, within the day the key is valid; after that, `join` again.
   `ah tool tailnet list` shows it online.

The policy needs no change: `tag:host` covers it.

**A host reinstalled, or its `PERSIST_DIR` wiped**, which loses its tailnet
identity:

1. `ah tool tailnet remove <host>`, so it keeps its name.
2. `ah tool tailnet join <host>`, and deploy ant-tunneler there.

**A host gone**: remove it from `services.json`, and
`ah tool tailnet remove <host>`. Its used key in secrets-db is harmless.

**Moving headscale off antworker007**: `/home/ant/persist/ant-switchboard` moves
with it. Its Noise key is the server's identity: without it every node joins
again. The router's forwards move to the new host. Backing that directory up is
an open question (`.agents/UNCLEAR.md`).

**The laptop stolen**: it holds the API key, all of secrets-db and the
`kasparlaptop` node. From another machine, `ssh antworker007` and:

1. `api-key.sh`, which expires the stolen key.
2. `headscale nodes delete` for the laptop's node, with the CLI over the socket
   the way `api-key.sh` runs it.

### Keys and rotation

| Key                             | Where it lives                                                        | Expires                  | Rotation                                                                             | If it leaks                                                                                       |
| ------------------------------- | --------------------------------------------------------------------- | ------------------------ | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------- |
| REST API key                    | prod's `ant_switchboard_api_key.secret.age`, on the laptop            | 100 years                | `ah tool tailnet rotate-api-key`; without a working key, `api-key.sh`                | Full management of the tailnet: rotate it                                                         |
| A host's pre-auth key           | `secrets-db/prod/hosts/<host>/`, shipped by every deploy              | a day, single-use        | None: it's dead once used                                                            | Unused and within its day, it joins a node as `tag:host`, which reaches only `kasparlaptop:13991` |
| A laptop's pre-auth key         | `secrets/dev/headscale_preauth_key.secret`, on the laptop, gitignored | a day, single-use        | None: it's dead once used                                                            | Unused and within its day, it joins a node as `kasparlaptop`, which reaches everything            |
| Node and machine keys           | tailscaled's state: `PERSIST_DIR` on hosts                            | never (`node.expiry: 0`) | `remove`, then `join` and a deploy                                                   | The node can be impersonated: `remove` it                                                         |
| headscale's TLS certificate     | the gateway's wildcard, `tls_cert` and `tls_key`                      | 90 days                  | ant-zookeeper renews it with 60 days left; ant-switchboard's next deploy installs it | As the gateway's                                                                                  |
| headscale's Noise and DERP keys | `/home/ant/persist/ant-switchboard`                                   | never                    | Not rotated: every node would join again                                             | The coordination server can be impersonated: as root on antworker007                              |

## Rollout

Steps 1 to 3 need no change on the router; everything after needs its forwards.
Without them nothing reaches headscale at its public name, not even a host on
the LAN through NAT loopback: `ah tool tailnet` can't make keys, and
ant-tunneler can't deploy, having no key.

1. Register both projects with ant-zookeeper (migrations 008 and 009). Make
   `headscale.typesofants.org` a DNS-only CNAME to `ip.typesofants.org`.
2. Deploy `ant-switchboard`. From a host,
   `curl --resolve headscale.typesofants.org:3267:<antworker007's address> https://headscale.typesofants.org:3267/health`
   answers. Until a laptop and a tagged host have joined, at step 6, headscale
   logs `policy tests failed at boot` on each start: the policy's `tests` name
   users and tags nothing has yet. It starts anyway.
3. ant-switchboard's API key: `api-key.sh`, as in Operations.
4. On the router, forward TCP 3267 and UDP 3478 to antworker007.
   `curl https://headscale.typesofants.org:3267/health` answers from outside the
   LAN and from a host, and `ah tool tailnet list` answers with no nodes. Then
   deploy ant-monitor, which probes it.
5. `ah tool tailnet join <host>` for each host, then deploy `ant-tunneler`:
   antworker007 first, with the route, then every other host. After each,
   `ah tool cluster members` shows every member alive with its LAN address, and
   `ah tool tailnet list` shows the host online.
6. The laptop joins: `ah tool tailnet join kasparlaptop`, then
   `ah dev ant-tunneler`. `tailscale netcheck` shows the embedded DERP region
   and no other.
7. From outside the LAN: `ah tool logs`, `ah tool metrics`,
   `ah tool cluster members`, `ssh antworker003.hosts.typesofants.org`, and
   `ah curl`. `tailscale ping <host>` says direct, not DERP.
8. At home, with tailscaled up: the same commands still work.
9. Close the `130NN` forwards except `13009`.

## Tests

- `ant-switchboard`'s `make release` runs `scripts/check-policy.sh`: headscale's
  own `policy check` against a throwaway headscale holding each user it names, a
  `tag:host` node and a `tag:router` node, so the policy's `tests` resolve. A
  policy that fails them never ships.
- `ant-tunneler/tests/run.sh` runs ant-switchboard and ant-tunneler as they
  deploy, from their Makefiles and `run.sh`, in Ubuntu 22.04 containers, with a
  test CA's certificate. A host, the router and the laptop join, and it checks:
  each node's tags come from its key; the router's route is approved by the
  policy alone; the laptop's peers are every host, and each host's only peer is
  the laptop; ant-matchmaker's `bind_addr` still picks each host's LAN address
  with tailscaled up; a restarted host logs back in with its single-use key
  used, at the same address. The containers' network has no internet and they
  trust only the test CA, so a runtime call to Tailscale's servers fails the
  run; it also checks every client's DERP map holds only the embedded region,
  that update checks are off, and that no log names a lookup of a Tailscale
  server.
- `ah tool tailnet`'s tests run a real headscale, from ant-switchboard's
  `scripts/throwaway-headscale.sh` with its policy: a laptop's key is single-use
  for its user, made when missing; a host's carries its tags; `join` tells a
  host from a laptop by `services.json` and the policy; `remove` deletes a node
  by name; `rotate-api-key` leaves only the new key working, and expires nothing
  when the new key can't be written.
- `ant-switchboard/tests/api-key.sh` runs `api-key.sh` as on a host: through the
  install's `current` link, as root with no environment, next to ant-switchboard
  started by its `run.sh`. The key it prints works on the REST API; a second run
  expires the first key; a run that can't print its key expires nothing; with no
  headscale running it fails with ANT-ERR-196.
- `ant-tunneler/tests/dev.sh` runs `ah dev ant-tunneler`'s `dev.sh` with fakes
  of brew, sudo, launchctl and tailscale: a first run installs a valid daemon
  running Homebrew's tailscaled with `--no-logs-no-support`, loads it, logs in
  to `ANT_SWITCHBOARD_URL` with the laptop's key and turns update checks off; a
  second run loads and logs in nothing again; a changed plist is reinstalled and
  reloaded; logged out with no key, it says to run `ah tool tailnet join`.
- `ant-matchmaker/tests/dev-client.sh`: `dev.sh`'s `client` variant binds the
  tailnet address when Tailscale is up, and leaves Consul to pick when it isn't.
