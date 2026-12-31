#!/bin/bash

set -euo pipefail

mkdir -p "$PERSIST_DIR"

# A subnet router forwards the tailnet's packets onto the LAN.
routes="${ANT_TUNNELER_ADVERTISE_ROUTES:-}"
if [[ -n "$routes" ]]; then
  echo 1 >/proc/sys/net/ipv4/ip_forward
fi

# Every setting, read by tailscaled as it starts, so tailscaled is the service's program and stops
# when told to. The pre-auth key is only read the first time: once registered, the host logs in
# with its state. The key's tags, tag:host and on the router tag:router, are the host's. Hosts keep
# their resolvers, and their LAN traffic stays on the LAN. Nor does tailscaled ask Tailscale for
# updates: a host's tailscaled is the version ant-tunneler deploys.
advertise=""
if [[ -n "$routes" ]]; then
  advertise="\"${routes//,/\",\"}\""
fi
cat >"$PERSIST_DIR/tailscaled.json" <<CONFIG
{
  "Version": "alpha0",
  "ServerURL": "$ANT_SWITCHBOARD_URL",
  "AuthKey": "file:$TYPESOFANTS_SECRET_DIR/headscale_preauth_key.secret",
  "acceptDNS": false,
  "acceptRoutes": false,
  "AdvertiseRoutes": [$advertise],
  "AutoUpdate": {"Check": false, "Apply": false}
}
CONFIG

# The host's identity, and so its tailnet address, stays in PERSIST_DIR across deploys. 41641 is
# Tailscale's own default, so a firewall rule for it holds. Nothing at runtime depends on Tailscale
# the company: tailscaled otherwise uploads its logs to Tailscale, even with our own coordination
# server.
exec "${TAILSCALED_BIN:-./tailscaled}" --config="$PERSIST_DIR/tailscaled.json" \
  --statedir="$PERSIST_DIR" --socket="$PERSIST_DIR/tailscaled.sock" --port=41641 \
  --no-logs-no-support
