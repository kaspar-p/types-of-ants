#!/bin/bash

set -euo pipefail

mkdir -p "$PERSIST_DIR"
socket="$PERSIST_DIR/tailscaled.sock"
tailscale() { "${TAILSCALE_BIN:-./tailscale}" --socket="$socket" "$@"; }

# A subnet router forwards the tailnet's packets onto the LAN.
routes="${ANT_TUNNELER_ADVERTISE_ROUTES:-}"
if [[ -n "$routes" ]]; then
  echo 1 >/proc/sys/net/ipv4/ip_forward
fi

# The host's identity, and so its tailnet address, stays in PERSIST_DIR across deploys. 41641 is
# Tailscale's own default, so a firewall rule for it holds. Nothing at runtime depends on Tailscale
# the company: tailscaled otherwise uploads its logs to Tailscale, even with our own coordination
# server.
"${TAILSCALED_BIN:-./tailscaled}" --statedir="$PERSIST_DIR" --socket="$socket" --port=41641 \
  --no-logs-no-support &
tailscaled_pid=$!
trap 'kill "$tailscaled_pid" 2>/dev/null || true' EXIT

until [[ -S "$socket" ]]; do
  if ! kill -0 "$tailscaled_pid" 2>/dev/null; then
    echo "ANT-ERR-195: tailscaled exited before it was up" >&2
    exit 1
  fi
  sleep 0.2
done

# The pre-auth key is only read the first time: once registered, the host logs in with its state.
# The key's tags, tag:host and on the router tag:router, are the host's. Hosts keep their resolvers,
# and their LAN traffic stays on the LAN.
tailscale up \
  --login-server="$ANT_SWITCHBOARD_URL" \
  --auth-key="file:$TYPESOFANTS_SECRET_DIR/headscale_preauth_key.secret" \
  --accept-dns=false \
  --accept-routes=false \
  --advertise-routes="$routes"
# Nor asks Tailscale for updates: a host's tailscaled is the version ant-tunneler deploys.
tailscale set --update-check=false --auto-update=false

wait "$tailscaled_pid"
