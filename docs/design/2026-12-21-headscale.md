# Headscale

The laptop reaches every host from anywhere, over a WireGuard network
coordinated by our own headscale on antworker008. `ah tool`, `ah curl`, `ah
deploy` and SSH work the same off the LAN as on it.

## Today

- The router forwards `130NN` to port 22 on `antworkerNNN`, both TCP and UDP
  (`docs/libre-notes.md`). SSH is the only way into the LAN from outside.
- `<host>.hosts.typesofants.org` resolves, publicly, to the host's LAN address
  (`192.168.1.x`). Every name on the fleet path is one of these, or a CNAME to
  one:
  - `ah tool logs`, `metrics` and `ant-monitor` call
    `https://ant-sawmill.typesofants.org`, `ant-monitor` and `ant-monitor-fe`
    (`anthill/src/cmd/tool/mod.rs`, `prod_url`). Each is a CNAME to
    `_gateway.typesofants.org`, then to antworker001.
  - `ah tool cluster` calls Consul's HTTP API on 3245 at the retry-join hosts in
    `prod.build.cfg` (`anthill/src/cmd/tool/cluster.rs`, `Consul::find`).
  - ant-zookeeper calls ant-host-agent on `<host>:3232`
    (`ant-zookeeper/src/event_loop/deploy.rs`, `replicate.rs`) and Consul on
    `<host>.hosts.typesofants.org:3245` (`ant-zookeeper/src/main.rs`).
- `ah curl` needs `ah dev ant-matchmaker client`, a Consul client agent on the
  laptop that joins the cluster (`ant-matchmaker/.anthill/dev.sh`). Its
  `bind_addr` is `{{ GetPrivateIP }}` (`ant-matchmaker/consul.hcl`), so it
  advertises whatever private address the laptop has. The servers gossip back
  to that address on 9991.
- ant-naming-domains runs ddclient, which keeps `ip.typesofants.org` and
  `prod-v2.typesofants.org` on the home's public IP (`prod.build.cfg`,
  `ANT_NAMING_DOMAINS_FQDN`).
- ant-gateway listens on 80 and 443 (`ant-gateway/nginx.conf`).
- ant-zookeeper renews one certificate for `typesofants.org`,
  `*.typesofants.org` and `*.beta.typesofants.org` (`routes/cert.rs`,
  `GATEWAY_CERTIFICATE_DOMAINS`). Hourly it checks whether the certificate has
  under 60 days left and, at most once a day, renews it with a DNS challenge.
  The result is written as the `tls_cert` and `tls_key` secrets of prod and
  beta. Nothing pushes them: a deploy of ant-gateway, whose anthill.json lists
  both secrets, puts them on its host, and nginx reads them from
  `/run/secrets` when it starts.
- ant-just-checking-in probes each public URL, and ant-monitor's
  `cert.expiring` alerts when one's certificate has under 7 days left
  (`ant-monitor/prometheus.yml.ctmpl`, `alerts.yaml`).
- The secrets doc's P0 plans a hand-made WireGuard network: the laptop and
  every host as peers, sshd and ant-host-agent listening only on it.

## Problems

- Away from home, every fleet name resolves to an address the laptop can't
  route to. `ah tool`, `ah curl` and `ah deploy` all fail; only SSH works.
- A Consul agent on the laptop off the LAN advertises an address the servers
  can't reach, so it never joins.
- The SSH ports are open to the internet, one per host, and each new host needs
  a new forward.

## Design

### Pieces

| Piece                         | Where           | What it does                                                                           |
| ----------------------------- | --------------- | -------------------------------------------------------------------------------------- |
| headscale                     | antworker008    | Coordination server: registers nodes, hands out keys, addresses, routes and the policy |
| headscale's embedded DERP     | antworker008    | Relays traffic when a direct connection fails, and helps set up direct connections     |
| tailscaled                    | every antworker | Puts the host on the tailnet, so it can dial the laptop back                           |
| subnet route `192.168.1.0/24` | antworker008    | Makes the LAN, and so every existing name, reachable from the tailnet                  |
| Tailscale app                 | the laptop      | Joins with `--login-server` pointing at headscale, accepts routes                      |

Two projects, following ant-matchmaker's pattern for a third-party binary: the
Makefile downloads a pinned release for each host's architecture and copies it
with its config into the build output.

- **`ant-switchboard`** is headscale, on antworker008 only, in
  `services.json`. Its data directory (SQLite, the Noise and DERP private keys
  headscale makes on first start) is backed up by ant-backing-it-up like a
  database.
- **`ant-tunneler`** is tailscaled, on every antworker in `services.json`,
  like ant-lumberjack. On antworker008 it also advertises the subnet route.

### Names and ports

- `headscale.typesofants.org` is a DNS-only (not proxied) CNAME to
  `ip.typesofants.org`, so ddclient keeps it current with no change. Every
  client stores this URL, so it never changes.
- headscale serves HTTPS on its own `primary` port, forwarded from the router
  to antworker008, not through ant-gateway. Its `server_url` carries the port.
  The embedded DERP serves on the same port.
- The router also forwards UDP 3478 (STUN) to antworker008 for the DERP.
- The DERP map is headscale's embedded region plus Tailscale's public regions,
  as fallback.
- Hosts keep using `<host>.hosts.typesofants.org`. With the subnet route those
  names work on the tailnet, so no code changes its URLs. MagicDNS stays off on
  hosts (`--accept-dns=false`), so tailscaled leaves their resolver alone.

### Certificate

The gateway's wildcard covers `headscale.typesofants.org`, so headscale serves
the same certificate. `ant-switchboard` lists `tls_cert` and `tls_key` in
its anthill.json, and headscale's `tls_cert_path` and `tls_key_path` point at
them. It installs a renewed certificate the way ant-gateway does: on its next
deploy. ant-zookeeper renews with 60 days left, so both have 60 days to be
deployed. `cert.expiring` covers headscale too: ant-monitor's Prometheus config
(`ant-monitor/prometheus.yml.ctmpl`) gets one more probe job, a copy of the
`typesofants.org` one with headscale's `/health` URL as its target. The probe
runs from inside the LAN, so it reaches the public IP only if the router does
NAT loopback (`.agents/UNCLEAR.md`).

### Joining

- **Hosts** join with a reusable pre-auth key tagged `tag:host`, made with
  `headscale preauthkeys create` and pushed to `ant-tunneler` as the secret
  `headscale_preauth_key`. Hosts never expire.
- **The laptop** joins as a user node with `tailscale up
  --login-server=https://headscale.typesofants.org:<port> --accept-routes`.
- **antworker008** joins with its own pre-auth key, tagged `tag:host` and
  `tag:router`, and runs `--advertise-routes=192.168.1.0/24`. The policy
  auto-approves the route for `tag:router`, so it needs no manual approval.
  Other hosts leave `--accept-routes` off, so their LAN traffic stays on the
  LAN.

### Policy

A JSON file in `ant-switchboard`, which headscale reads at start
(`policy.mode: file`). Default deny, then:

- The laptop's user reaches `tag:host:*` and `192.168.1.0/24:*`.
- `tag:host` reaches the laptop's user only on 9991 (TCP and UDP), the laptop
  Consul agent's gossip port.
- Nothing between hosts: they talk over the LAN.

### The laptop's Consul agent

`dev.sh`'s `client` variant passes `-advertise=$(tailscale ip -4)` when
tailscaled is up, so the servers gossip back to the laptop's tailnet address.
The servers reach it over their own tailscaled. The laptop reaches the servers'
LAN addresses through the subnet route.

### Consul stays on the LAN

`consul.hcl`'s `bind_addr` and `client_addr` use `{{ GetPrivateIP }}`, which
picks one private address by go-sockaddr's ranking. With tailscaled up, a host
has a `100.x` address too, and if Consul picked it the cluster would gossip
over the tailnet. Both instead leave out Tailscale's range:

```hcl
bind_addr   = "{{ GetPrivateInterfaces | exclude \"network\" \"100.64.0.0/10\" | attr \"address\" }}"
client_addr = "127.0.0.1 {{ GetPrivateInterfaces | exclude \"network\" \"100.64.0.0/10\" | attr \"address\" }}"
```

`100.64.0.0/10` is where Tailscale always takes its IPv4 addresses, so this
holds whatever the LAN's subnet is. On the laptop, `-advertise` overrides it.

### Not circular

- ant-zookeeper deploys both projects. It reaches hosts over the LAN, never the
  tailnet, so a broken headscale or tailscaled never stops the deploy that
  fixes it.
- From outside, a broken headscale cuts the laptop off. One SSH forward stays
  open (`13009`, to antworker009) as the way back in, until ant-zookeeper runs
  on a host and has a way in of its own.
- headscale and the DERP don't depend on ant-gateway. Its certificate comes
  from ant-zookeeper, which leaves 60 days to deploy it.

### What it replaces

- The hand-made WireGuard network in the secrets doc's P0. Its source
  allowlist on ant-host-agent assumed the laptop's packets carry the laptop's
  own address. Through the subnet route they carry antworker008's. The mTLS
  doc already drops the source allowlist for client certificates. Until then,
  `ah` calls ant-host-agent at the host's tailnet address, which keeps the
  laptop's address.
- The `130NN` SSH forwards, except `13009`.

## Rollout

1. `ant-switchboard` on antworker008: certificate, DNS name, router forwards.
   `curl https://headscale.typesofants.org:<port>/health` from outside the LAN
   answers.
2. The laptop joins. `tailscale netcheck` shows the embedded DERP region.
3. ant-matchmaker with the new `bind_addr` and `client_addr`, before any host
   has a `100.x` address. `ah tool cluster members` shows every member at the
   same LAN address as before.
4. `ant-tunneler` on antworker008 with the route, then on every other host.
   After each, `ah tool cluster members` shows every member alive with its LAN
   address, and `headscale nodes list` shows the host with no expiry.
5. From outside the LAN: `ah tool logs`, `ah tool metrics`, `ah tool cluster
   members`, `ssh antworker003.hosts.typesofants.org`, and `ah curl` after `ah
   dev ant-matchmaker client`. `tailscale ping <host>` says direct, not DERP.
6. At home, with the Tailscale app up: the same commands still work.
7. Close the `130NN` forwards except `13009`.

## Tests

- `ant-switchboard`'s build validates the policy file with headscale's own
  policy check, so a broken policy never ships.
- The policy's rules are tested against headscale in a container: the laptop
  user reaches `tag:host` on any port, `tag:host` reaches the laptop only on
  9991, and one host can't reach another over the tailnet.
- `dev.sh`'s `client` variant advertises the tailnet address when tailscaled
  is up, and the private address when it isn't.
