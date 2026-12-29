#!/bin/bash

set -euxo pipefail

repository_root="$(git rev-parse --show-toplevel)"

# Usage: ah dev ant-matchmaker [node:1/N | node:2/N | node:3/N]
# Omitting the arg (or node:1/1) runs a single-node cluster that immediately elects itself leader.
# Every variant is a cluster on this laptop alone, bound to 127.0.0.1: left to pick, Consul takes
# the network's address and breaks once the laptop moves to another network. The laptop reaches
# prod's and beta's cluster through a server's API over mutual TLS instead (anthill's Consul).
NODE_VARIANT="${1:-single}"

# The Consul version the fleet runs, from the Makefile, not whatever is installed.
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
  echo "Usage: ah dev ant-matchmaker [single | node:1/1 | node:1/3 | node:2/3 | node:3/3]"
  exit 1
fi

exec "$repository_root/projects/ant-matchmaker/.anthill/run.sh"
