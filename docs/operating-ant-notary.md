# Operating ant-notary

ant-notary is the fleet's CA: spire-server on antworker004, with ant-notary-db
as its datastore and ant-notary-agent (spire-agent) on every host. Why it works
this way is in `docs/design/2026-12-13-mtls.md`; this is what to do, in order.
Finish each step, and its check, before starting the next.

## If: a new host

1. **Bootstrap the host** with `docs/libre-notes.md`, Install the bootstrap
   services. It installs ant-matchmaker, ant-notary-agent and ant-host-agent by
   hand, joins the host, and restarts ant-notary-agent. Why by hand:
   ant-host-agent serves only mutual TLS, so nothing can be deployed to a host
   before it has its certificate.
2. **Deploy as usual.** The first deploy of each bootstrap service replaces its
   hand-installed copy.

## If: a host is gone

1. **`ah tool notary leave <host>`.** Deletes its entries and evicts its agent,
   so its certificate can't be renewed.
2. **Remove it from `services.json`.** So nothing deploys to it again.

## If: an agent refused

You see: `notary.agent_down` fires, and ant-notary-agent's log says "Agent needs
to re-attest" or "Agent failed re-attestation; removing SVID and shutting down".
It happens after a restore from a backup older than the agent's last renewal,
after a restore with no backup, and to a host off longer than 60 days. Its
services keep running from their files meanwhile, for up to 45 days.

1. **`ah tool notary join <host>`.** A new single-use token, valid 10 minutes.
   The agent already deleted its own certificate, so a token is all it needs.
2. **`ssh <host> 'sudo systemctl restart ant-notary-agent'`**, within the 10
   minutes. Why: the agent reads the token only when it starts.
3. **Check:** `notary.agent_down` resolves within the hour, and
   `ah tool metrics query 'ant_tls_certificate_issued_timestamp_seconds{service="ant-notary-agent"}'`
   shows the host's agent certificate issued just now.

## If: a long trip

ant-notary can be down for 45 days without anything noticing, except in the
weeks before the yearly intermediate change: certificates are capped at their
intermediate's expiry, down to about 7 days just before it.

1. **`ah tool notary rotate-intermediate`.** Signs a new intermediate and makes
   it the one that signs, instead of 30 days before the active one expires, so
   certificates get its full year before the trip. It prints when the new one
   expires.

## If: antworker004 is lost

ant-notary and ant-notary-db can start on another board: neither needs an
entry, and agents trust the root, not the intermediate, so a new intermediate is
trusted at once.

1. **Place ant-notary-db and ant-notary on another board in `services.json`.**
2. **`ah deploy --block ant-notary-db ant-notary`.** spire-server reads the root
   from its secrets and signs a new intermediate.
3. **Restore ant-notary-db's newest backup**, if ant-archive is still up, with a
   `restore.sh` like ant-data-farm's, then
   `ah deploy --block ant-notary` to restart spire-server on it. When
   antworker004 itself is gone, ant-archive is too (it runs there), so skip
   this: ant-notary starts empty.
4. **Join every refused host** (An agent refused). After an empty start that's
   every host, and each `join` writes its host's `machine.<host>` entry again;
   after a restore, only the hosts whose agent renewed since the backup, about
   one in 360.

## If: the root is replaced

When `tls.root_expiring` fires (a year before the 10-year root expires), or at
once when the root's key or an intermediate's key may have leaked. This replaces
it without any service losing its certificate: everything trusts both roots
before anything is signed by the new one, and the old one goes only once nothing
uses it.

ant-notary is deployed three times, and `rotate-intermediate` runs twice, for
different reasons: the first time so the hosts learn the new root, the second so
the new root signs. spire-server reads its root files only when it signs an
intermediate, so a deploy alone, which only gives it the new files, changes
nothing until `rotate-intermediate`.

`ah tool notary list-roots` shows where you are at any step: each root in
`notary_roots`, as `signs`, `next` or `retired`, with the subject key ID the
other commands take.

1. **`ah tool notary list-roots`.** One root, `signs`. A `next` root means a
   replacement was started already: go on from step 3.
2. **`ah tool notary add-root`.** Makes the new root, kept as
   `notary_next_root_key` and `notary_next_root_certificate`, and adds its
   certificate to `notary_roots`. Nothing on the hosts changes yet.
3. **`ah deploy --block ant-notary`.** Puts the new `notary_roots` on
   antworker004. spire-server restarts; agents keep serving through it.
4. **`ah tool notary rotate-intermediate`.** spire-server signs an
   intermediate, still with the old root, and reads `notary_roots` while it
   does, which puts the new root in the bundle every agent hands out.
5. **Check:** within a minute or two, every host holds both roots. This shows
   two fingerprints, each with the number of hosts:

   ```bash
   ah tool metrics query 'count by (fingerprint) (ant_tls_roots)'
   ```

   Don't go on until it does: a host without the new root would refuse
   certificates the new root signs. Then `ah deploy --block ant-matchmaker`:
   Consul reads `roots.pem` only when it starts, and would refuse Prometheus's
   and the laptop's certificates once the new root signs them.
6. **`ah tool notary mint-laptop`.** The laptop isn't a host: its certificates,
   yours and ant-zookeeper's, hold the roots from when they were minted, up to
   2 days ago. Minted now, they trust the new root too. Without it,
   ant-zookeeper refuses every agent once steps 9 and 11 move them to the new
   root, and deploys fail with `UnknownIssuer`.
7. **`ah tool notary switch-root`.** Makes the new root `notary_root_key` and
   `notary_root_certificate`, the one spire-server signs with.
8. **`ah deploy --block ant-notary`.** Puts those files on antworker004.
9. **`ah tool notary rotate-intermediate`.** Signs a new intermediate, this
   time with the new root, and makes it the one that signs.
10. **Write down the time**, `date +%s`, as `SWITCHED`, and the `retired` root's
    ID from `ah tool notary list-roots`, as `OLD`.
11. **`ah tool notary taint-root $OLD`.** Every agent replaces its own
    certificate and every service's within seconds, from the new intermediate.
12. **`ah tool notary mint-laptop`** again. The laptop's own certificates are
    still the old root's, and hosts refuse them once step 16 revokes it.
13. **Check:** nothing on any host was issued before `SWITCHED`, files or what
    ports serve. Empty means done:

    ```bash
    ah tool metrics query "ant_tls_certificate_issued_timestamp_seconds < $SWITCHED"
    ```

14. **`ah tool notary drop-root $OLD`.** Takes the old root out of
    `notary_roots`.
15. **`ah deploy --block ant-notary`.** Puts that `notary_roots` on
    antworker004. This has to come before step 16: a root still in
    `notary_roots` comes back into the bundle at the next signing, even after
    it's revoked.
16. **`ah tool notary revoke-root $OLD`.** Takes the old root out of every
    host's `roots.pem`, so nothing trusts it anymore.
17. **Check:** one fingerprint, on every host. Each host's agent picks up the
    revocation at its next sync, so hosts drop it one by one, over minutes:

    ```bash
    ah tool metrics query 'count by (fingerprint) (ant_tls_roots)'
    ```

18. **`ah tool notary mint-laptop`** a third time. The laptop's `roots.pem`
    files were minted before the revoke and still trust the old root.

## If: the laptop is stolen

1. **From another machine, remove its SSH key from every host's
   `authorized_keys`**, as `docs/design/2026-12-21-headscale.md`'s stolen-laptop
   runbook does. With it, the laptop could mint any identity.
2. **Replace the root** (above), if waiting is too long: the certificates it
   already minted, `user.<name>` and `service.ant-zookeeper.infra` in its
   `secrets/dev/tls/`, work until they expire, at most 47 days.
