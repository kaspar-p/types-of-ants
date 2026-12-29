#!/bin/bash

set -euxo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# Usage: ah dev ant-matchmaker [node:1/N | node:2/N | node:3/N]
# Omitting the arg (or node:1/1) runs a single-node cluster that immediately elects itself leader.
# Every variant but client is a cluster on this laptop alone, bound to 127.0.0.1: left to pick,
# Consul takes the network's address and breaks once the laptop moves to another network.
NODE_VARIANT="${1:-single}"

# The Consul version the fleet runs, from the Makefile, not whatever is installed: a newer client
# calls RPCs the servers don't have, and each one logs an error there.
case "$(uname -m)" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no Consul build for $(uname -m)" >&2 && exit 1 ;;
esac
build="$PERSIST_DIR/build"
make -s -C "$repository_root/projects/ant-matchmaker" release \
  PROMETHEUS_OS="$(uname -s | tr '[:upper:]' '[:lower:]')" HASHICORP_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$build"
export BIN="$build/consul"
export PERSIST_DIR="$repository_root/projects/ant-matchmaker/dev-fs/consul-data"

if [[ "$NODE_VARIANT" == "single" || "$NODE_VARIANT" == "node:1/1" ]]; then
  echo "Starting single-node Consul cluster..."
  export ANT_MATCHMAKER_SERVER_FLAGS="-server -node=local-node1 -bootstrap-expect=1 -bind=127.0.0.1"
  export ANT_MATCHMAKER_RETRY_JOIN_FLAGS=""

elif [[ "$NODE_VARIANT" == "client" ]]; then
  # One cluster holds prod and beta, told apart by each service's role, so this one client reaches
  # both: "ah curl ant-on-the-web:beta" and ":prod" filter by role.
  echo "Starting a client of the typesofants cluster (port ${ANT_MATCHMAKER_CLIENT_HTTP_PORT})..."
  # It joins with prod's gossip key, decrypted into a directory only this user reads. Consul reads
  # it once, as it starts, so it's removed as soon as Consul answers, or after a minute if it never
  # does. Not by a trap: `ah dev` stops Consul with SIGKILL, which runs none.
  TYPESOFANTS_SECRET_DIR="$(mktemp -d)"
  export TYPESOFANTS_SECRET_DIR
  (umask 077 && ah tool secret read prod consul_gossip_encryption_key \
    >"$TYPESOFANTS_SECRET_DIR/consul_gossip_encryption_key.secret")
  (
    for _ in $(seq 300); do
      curl -sf -o /dev/null "http://127.0.0.1:$ANT_MATCHMAKER_CLIENT_HTTP_PORT/v1/agent/self" && break
      sleep 0.2
    done
    rm -rf "$TYPESOFANTS_SECRET_DIR"
  ) &
  ANT_MATCHMAKER_RETRY_JOIN_FLAGS="$(sed -n 's/^ANT_MATCHMAKER_RETRY_JOIN_FLAGS="\(.*\)"$/\1/p' \
    "$repository_root/projects/ant-zookeeper/dev-fs/dev-fs/envs/prod.build.cfg")"
  export ANT_MATCHMAKER_RETRY_JOIN_FLAGS
  export ANT_MATCHMAKER_HTTP_PORT="$ANT_MATCHMAKER_CLIENT_HTTP_PORT"
  export ANT_MATCHMAKER_GOSSIP_PORT="$ANT_MATCHMAKER_CLIENT_GOSSIP_PORT"
  export ANT_MATCHMAKER_SERVER_PORT="$ANT_MATCHMAKER_CLIENT_SERVER_PORT"
  ANT_MATCHMAKER_SERVER_FLAGS="-node=$(hostname)"
  # With Tailscale up, the client binds the laptop's tailnet address: the servers gossip back to it,
  # which they reach from anywhere, and its RPCs to them leave from it. Advertising it alone left
  # Consul bound to a private address, which it sends RPCs from too, and the tailnet doesn't carry
  # packets from an address that isn't on it. Without Tailscale, Consul picks the laptop's private
  # address, reached only on the LAN.
  if command -v tailscale >/dev/null && tailnet_address="$(tailscale ip -4 2>/dev/null)" &&
    [[ -n "$tailnet_address" ]]; then
    ANT_MATCHMAKER_SERVER_FLAGS="$ANT_MATCHMAKER_SERVER_FLAGS -bind=$tailnet_address"
  fi
  export ANT_MATCHMAKER_SERVER_FLAGS

  PERSIST_DIR="$(dirname "$PERSIST_DIR")/consul-data-client"
  export PERSIST_DIR

elif [[ "$NODE_VARIANT" == "node:1/3" ]]; then
  echo "Starting 3-node cluster: node 1 of 3"
  export ANT_MATCHMAKER_SERVER_FLAGS="-server -node=local-node1 -bootstrap-expect=3 -bind=127.0.0.1"
  export ANT_MATCHMAKER_RETRY_JOIN_FLAGS=""

elif [[ "$NODE_VARIANT" == "node:2/3" ]]; then
  echo "Starting 3-node cluster: node 2 of 3"
  export ANT_MATCHMAKER_SERVER_FLAGS="-server -node=local-node2 -bootstrap-expect=3 -bind=127.0.0.1"
  export ANT_MATCHMAKER_GOSSIP_PORT="9991"
  export ANT_MATCHMAKER_HTTP_PORT="9992"
  export ANT_MATCHMAKER_SERVER_PORT="9993"
  export ANT_MATCHMAKER_RETRY_JOIN_FLAGS="-retry-join 127.0.0.1:$ANT_MATCHMAKER_GOSSIP_PORT"
  PERSIST_DIR="$(dirname "$PERSIST_DIR")/consul-data2"
  export PERSIST_DIR

elif [[ "$NODE_VARIANT" == "node:3/3" ]]; then
  echo "Starting 3-node cluster: node 3 of 3"
  export ANT_MATCHMAKER_SERVER_FLAGS="-server -node=local-node3 -bootstrap-expect=3 -bind=127.0.0.1"
  export ANT_MATCHMAKER_GOSSIP_PORT="9994"
  export ANT_MATCHMAKER_HTTP_PORT="9995"
  export ANT_MATCHMAKER_SERVER_PORT="9996"
  export ANT_MATCHMAKER_RETRY_JOIN_FLAGS="-retry-join 127.0.0.1:$ANT_MATCHMAKER_GOSSIP_PORT"
  PERSIST_DIR="$(dirname "$PERSIST_DIR")/consul-data3"
  export PERSIST_DIR

else
  echo "Usage: ah dev ant-matchmaker [client | single | node:1/1 | node:1/3 | node:2/3 | node:3/3]"
  exit 1
fi

exec "$repository_root/projects/ant-matchmaker/.anthill/run.sh"
