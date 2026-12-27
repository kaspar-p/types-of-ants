#!/bin/bash

set -euo pipefail

config_dir="${CONFIG_DIR:-.}"

mkdir -p "$PERSIST_DIR/data" /run/spire
# `ah tool notary join` writes a single-use token into join/ over SSH as the ant user, without sudo:
# its group is the persist directory's, ant's on a host. Once the agent has its own certificate, in
# data/, it renews with that and ignores the token.
install -d -m 2770 -g "$(stat -c %g "$(dirname "$PERSIST_DIR")")" "$PERSIST_DIR/join"
join=()
if [[ -f "$PERSIST_DIR/join/join_token" ]]; then
  join=(-joinToken "$(cat "$PERSIST_DIR/join/join_token")")
fi

echo "Starting service..."
# consul-template follows where ant-notary is registered, and starts the agent again when it moves:
# spire-agent reads its config only at start. LOOPBACK_HOST is this host as the process reaches it,
# 127.0.0.1, or the laptop as host.docker.internal from dev's container.
exec "${CONSUL_TEMPLATE_BIN:-./consul-template}" \
  -consul-addr "${LOOPBACK_HOST:-127.0.0.1}:$ANT_MATCHMAKER_HTTP_PORT" \
  -template "$config_dir/agent.conf.ctmpl:$PERSIST_DIR/agent.conf" \
  -exec "${SPIRE_AGENT_BIN:-./spire-agent} run -config $PERSIST_DIR/agent.conf ${join[*]}" \
  -exec-kill-signal SIGTERM
