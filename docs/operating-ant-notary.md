# Operating ant-notary

ant-notary is the fleet's CA: spire-server on antworker004, with ant-notary-db
as its datastore and ant-notary-agent (spire-agent) on every host. Why it works
this way is in `docs/design/2026-12-13-mtls.md`; this is what to do.

`spire-server` commands run on ant-notary's host as the ant user, without sudo:
its admin socket, `/home/ant/persist/ant-notary/admin/api.sock`, is in ant's
group, as
`ssh antworker004 /home/ant/service/ant-notary/current/spire-server ... -socketPath /home/ant/persist/ant-notary/admin/api.sock`.

## If: a new host

1. The bootstrap in `docs/libre-notes.md`, which installs ant-matchmaker,
   ant-notary-agent and ant-host-agent by hand: ant-host-agent serves only
   mutual TLS, so nothing can be deployed there before the host has its
   certificate.
2. `ah tool notary join <host>`, as its last step. It makes a single-use join
   token for `node/<host>`, valid 10 minutes, writes it over SSH into
   ant-notary-agent's `PERSIST_DIR/join/` on the host, where the agent joins
   with it at its next start, and writes the host's `machine.<host>` entry.
3. Deploy as usual.

## If: a host is gone

1. `ah tool notary leave <host>` deletes its entries and evicts its agent.
2. Remove it from `services.json`.

## If: an agent refused

`notary.agent_down` fires, and ant-notary-agent's log says "Agent needs to
re-attest" or "Agent failed re-attestation; removing SVID and shutting down". It
happens after a restore from a backup older than the agent's last renewal, after
a restore with no backup, and to a host off longer than 60 days.

The agent has already deleted its own certificate, so a new token is enough:

```bash
ah tool notary join <host>
```

Its services keep running from their files meanwhile, for up to 45 days.

## If: a long trip

ant-notary can be down for 45 days without anything noticing, except in the
weeks before the yearly intermediate change: certificates are capped at their
intermediate's expiry, down to about 7 days just before it. The date is on
`ops`' TLS row, `ant_tls_next_intermediate_timestamp_seconds`. If a trip
overlaps it, switch early, before leaving:

```bash
spire-server localauthority x509 prepare
spire-server localauthority x509 show   # the prepared authority's ID
spire-server localauthority x509 activate -authorityID <prepared>
```

## If: antworker004 is lost

ant-notary and ant-notary-db can start before ant-notary is up: neither needs an
entry, and ant-notary-db's LAN port is refused until its files arrive.

1. Place ant-notary-db and ant-notary on another board in `services.json`, and
   deploy both. spire-server reads the root from its secrets and signs a new
   intermediate. Every agent still trusts it: they hold the root, not the
   intermediate.
2. ant-archive runs on antworker004 too, so its backups of ant-notary-db are out
   of reach and ant-notary starts empty. Where ant-archive is still up, as when
   only ant-notary-db's data is lost, restore the newest backup instead, with a
   `restore.sh` like ant-data-farm's, and restart ant-notary.
3. `ah tool notary reconcile` makes the entries match `services.json`.
4. Every refused agent needs a join (An agent refused): every host after an
   empty start, otherwise only those that renewed since the backup, about one
   in 360.

## If: root is expiring soon

Before the root is 10 years old (`tls.root_expiring`, a year ahead), or at once
when the root's key or the intermediate's may have leaked. Each step finishes
before the next starts. Each deploy of ant-notary restarts spire-server; agents
keep serving through it.

1. **Trust the new root.** `ah tool notary add-root` makes a new root and adds
   its certificate to `notary_roots`. Deploy ant-notary, then
   `spire-server localauthority x509 prepare`. Editing the file isn't enough:
   spire-server reads it only when it signs. Every `roots.pem` holds both roots
   within a minute. Loki restarts for it. Send alex01's, hisbaan01's and
   greg01's owners the new `notary_roots`.
2. **Sign with it.** `ah tool notary switch-root` makes the new root's key and
   certificate `notary_root_key` and `notary_root_certificate`. Deploy
   ant-notary, then `localauthority x509 prepare`, which replaces any prepared
   intermediate with one the new root signs, and
   `localauthority x509 activate -authorityID <prepared>`.
3. **Replace every certificate.**
   `spire-server upstreamauthority taint -subjectKeyID <old root>`. Every agent
   replaces its own certificate and every service's within seconds.
   `localauthority x509 taint` is refused while the root is a file.
4. **Forget the old root.** Once
   `ant_tls_certificate_expiry_timestamp_seconds{source="served"}` shows every
   port serving a certificate from the new root:
   1. `ah tool notary drop-root <old root>` takes it out of `notary_roots`.
      Deploy ant-notary.
   2. `spire-server upstreamauthority revoke -subjectKeyID <old root>` takes it
      out of every `roots.pem`.

   In that order: a root still in `notary_roots` comes back into the bundle at
   the next signing, even after it's revoked.

A root's subject key ID is `openssl x509 -noout -ext subjectKeyIdentifier`,
lowercase without colons, as `spire-server localauthority x509 show` prints it.

## If: the laptop is stolen

1. From another machine, remove its SSH key from every host's `authorized_keys`,
   as `docs/design/2026-12-21-headscale.md`'s stolen-laptop runbook does. Its
   SSH key could mint any identity.
2. The certificates it minted, in its `secrets/dev/tls/`, `user.<name>` and
   `service.ant-zookeeper.infra`, work until they expire, at most 47 days. To
   end them sooner, replace the root.
