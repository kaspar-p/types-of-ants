# Adding a remote `ant-archive-storage` service

This is only necessary if they aren't running within typesofants infrastructure,
and therefore don't have:

1. A local `ant-matchmaker` Consul agent to let them be discoverable
2. A local `ant-host-agent` deployment agent.

## Step: Register with Consul

First, get the hostname + port that this project should be accessible at. Write
that into a JSON file like:

```json
{
  "Datacenter": "typesofants",
  "Node": "node-display-name-here",
  "Address": "hostname.ant-archive-node-here.com",
  "Service": {
    "ID": "ant-archive-storage-on-xyz",
    "Service": "ant-archive-storage",
    "Port": 443,
    "Meta": {
      "role": "prod",
      "scheme": "https",
      "metrics_scheme": "https",
      "metrics_address": "metrics.ant-archive-node-here.com",
      "metrics_port": "443"
    }
  }
}
```

`Meta.role` is the part of the fleet the service belongs to (`prod`, `beta` or
`infra`), lookups only find services in their own role.

`Meta.scheme` is how the node's `Port` is reached, `https` for a node behind TLS
of its own. ant-archive reads it to place chunks on the node, and
ant-backing-it-up to put ant-archive-db's backups there, refusing a node without
it. A node registered here has no `typesofants:service` tag, so both reach it
over its own public TLS, not the fleet's mutual TLS.

The `metrics_*` keys are where ant-monitor scrapes the node's `METRICS_PORT`, as
its owner serves it: `metrics_address` only when it isn't `Address`, like a
domain of its own, `metrics_port` and `metrics_scheme`. Without `metrics_port`
the node isn't scraped. `projects/ant-archive-storage/external-services/` holds
each node's file.

> NOTE: it's important that that `Node` here matches the secret-prefix in the
> client secrets, which is structured as
>
> ```txt
> node:username:password
> node2:username:password
> ```
>
> So it's important that it's `"Node": "node"` or `"Node": "node2"`.

Then put it in the cluster's catalog, through one of the servers' agents, no
local Consul client needed:

```bash
ah tool ant-archive register-external-service node-display-name-here
```

It refuses a file whose `Node` isn't its name or that has no `Meta.scheme`, and
prints what the catalog holds for the node once it's in. The catalog replicates
it to every agent. Run it again after changing the file: registering replaces
the node's entry.

## Step: Give it its users

The node lets in the users its `ant_archive_storage_auth` secret lists, one
`user:base64(sha256(password))` line each, followed by `:` and the namespaces
the user may use, like ant-backing-it-up's `:.sys-bootstrap`, where a line
without them means `main`. The passwords are the clients' own, like
ant-archive's line for the node in `ant_archive_storage_client_auths`, so the
node's file is derived from them, for each client
`projects/ant-archive-storage/clients.json` lists:

```bash
# A password for the node in each client's secret, if it has none yet
ah tool ant-archive rotate-node-password node-display-name-here --client ant-archive
ah tool ant-archive rotate-node-password node-display-name-here --client ant-backing-it-up

# The node's file, kept in secrets-db with the others
ah tool ant-archive derive-node-auth node-display-name-here \
  | ah tool secret create prod ant_archive_storage_auth --host node-display-name-here --format user_hash
```

Send its owner
`ah tool secret read prod ant_archive_storage_auth --host node-display-name-here`
out of band, installed as the node's `ant_archive_storage_auth.secret`. It holds
only hashes. Then deploy ant-archive and ant-backing-it-up, which log in with
the new passwords.

## Step: Enable in `ant-archive-db`

The dynamic set of nodes is not useful for the persistence layer, where we have
to be certain which node an object is on, so there's the table
`archive_storage_node` that holds this information.

If not already there, create a row:

```sql
BEGIN;

insert into archive_storage_node
  (host_id, is_active, capacity_bytes, protocol)
values
  ('node-display-name-here', true, 0, 'https')
;

COMMIT;
```

Where the `host_id` does need to match what `Node` is configured as, in Consul.
The capacity bytes initially being set to zero means that this node will not
qualify for any object placement. Setting `is_active=false` would achieve the
same thing.

`capacity_bytes` is counted in shard bytes, what `ant-archive` sends to the
node: each chunk's ciphertext (plaintext plus a 16-byte AES-GCM tag), split by
the redundancy scheme. The files on disk are slightly larger, by the transport
encryption and a version byte per blob.

## Step: Test with object-specific placement

A client whose `can_select_storage_node` capability is set can force an upload
onto a specific node with a header naming its `storage_node_id` or `host_id`:

```bash
curl -X PUT "$ANT_ARCHIVE/o/$BUCKET/test-key" \
  -H "Authorization: Bearer $TOKEN" \
  -H "X-Ant-Capability-Can-Select-Storage-Node: node-display-name-here" \
  --data 'hello'
```

The forced node is used even when its capacity is 0, so this works before the
node is opened up for general placement. Without the capability, the header is
ignored.

## Step: Add it to `services.json`

List the host with `"auto_deployable": false`, since the deployment system can't
reach hosts outside typesofants infrastructure. Its services are updated by
hand.
