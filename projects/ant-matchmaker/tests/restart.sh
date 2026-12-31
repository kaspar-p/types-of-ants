#!/bin/bash

# A host's ant-matchmaker restarting, as its deploy does, keeps the host's services in the catalog:
# every other host's discovery, like ant-lumberjack's of ant-sawmill, still finds them while it's
# down, and finds them passing once it's back. Only ant-host-agent removes a service, by
# deregistering it. Runs the Consul the fleet runs: a server, and a client on a second "host".

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

work="$(mktemp -d)"
server_pid=""
client_pid=""
trap 'kill "$server_pid" "$client_pid" 2>/dev/null; wait 2>/dev/null; rm -rf "$work"' EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

case "$(uname -m)" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) fail "no Consul build for $(uname -m)" ;;
esac
make -s -C "$project_dir" release PROMETHEUS_OS="$(uname -s | tr '[:upper:]' '[:lower:]')" \
  HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/build" 2>/dev/null

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
mkdir "$work/secrets"
echo "encrypt = \"$(head -c 32 /dev/urandom | base64)\"" >"$work/secrets/consul_gossip_encryption_key.secret"

server_port="$(free_port)"
server_gossip_port="$(free_port)"
client_port="$(free_port)"
client_gossip_port="$(free_port)"

# Starts an agent as ant-host-agent does: $1 its name, $2 its HTTP port, $3 its gossip port, then
# its server and join flags. Its data directory stays across restarts, as ~/persist does.
start() {
  local name="$1" http_port="$2" gossip_port="$3" server_flags="$4" join_flags="$5"
  (
    cd "$work/build"
    BIN=./consul PERSIST_DIR="$work/persist-$name" TYPESOFANTS_SECRET_DIR="$work/secrets" \
      ANT_MATCHMAKER_HTTP_PORT="$http_port" ANT_MATCHMAKER_GOSSIP_PORT="$gossip_port" \
      ANT_MATCHMAKER_SERVER_PORT="$(free_port)" ANT_MATCHMAKER_SERVER_FLAGS="$server_flags" \
      ANT_MATCHMAKER_RETRY_JOIN_FLAGS="$join_flags" \
      exec "$project_dir/.anthill/run.sh"
  ) >>"$work/$name.log" 2>&1 &
}

# Waits for $2 to succeed against the agent on port $1, printing its log on giving up.
until_ok() {
  local port="$1" check="$2" name="$3"
  for _ in $(seq 200); do
    eval "$check" >/dev/null 2>&1 && return
    sleep 0.1
  done
  cat "$work/$name.log" >&2
  fail "$name: gave up waiting for: $check"
}

start server "$server_port" "$server_gossip_port" "-server -bootstrap-expect=1 -node=server" ""
server_pid=$!
until_ok "$server_port" "curl -sf http://127.0.0.1:$server_port/v1/status/leader | grep -q :" server
address="$(curl -sf "http://127.0.0.1:$server_port/v1/agent/self" | jq -r .Member.Addr)"

start_client() {
  start client "$client_port" "$client_gossip_port" "-node=client" \
    "-retry-join=$address:$server_gossip_port"
  client_pid=$!
}
start_client
until_ok "$client_port" "curl -sf http://127.0.0.1:$client_port/v1/catalog/nodes | jq -e 'length == 2'" client

# As ant-host-agent registers a service on its host's agent.
curl -sf -X PUT "http://127.0.0.1:$client_port/v1/agent/service/register" \
  -d '{"Name": "ant-sawmill", "Port": 3270}' >/dev/null
# Settled once the leader has marked the node alive too, or a sync still in flight can register the
# node again after it leaves.
until_ok "$server_port" "curl -sf 'http://127.0.0.1:$server_port/v1/health/service/ant-sawmill?passing' | jq -e 'length == 1'" server

# systemd stops the unit with SIGTERM. Discovery watches the catalog, so the service must never
# leave it, not even for a moment: Consul re-registers a leaving node's services in a last sync,
# which hides their removal from a single look afterwards, and leaves a node without its
# serfHealth. Watched until the catalog marks the node failed, its serfHealth critical, as it
# does for a host that's down: discovery then knows it isn't passing.
(
  while :; do
    curl -sf "http://127.0.0.1:$server_port/v1/catalog/service/ant-sawmill" | jq length
    sleep 0.05
  done
) >"$work/counts" &
watcher_pid=$!
kill -TERM "$client_pid"
wait "$client_pid" 2>/dev/null || true
until_ok "$server_port" "curl -sf http://127.0.0.1:$server_port/v1/health/node/client | jq -e 'any(.[]; .CheckID == \"serfHealth\" and .Status == \"critical\")'" server
kill "$watcher_pid"
wait "$watcher_pid" 2>/dev/null || true
! grep -qx 0 "$work/counts" ||
  fail "the client's service left the catalog while its agent stopped"
echo "ok: a stopped agent's services stay in the catalog" >&2

start_client
until_ok "$server_port" "curl -sf 'http://127.0.0.1:$server_port/v1/health/service/ant-sawmill?passing' | jq -e 'length == 1'" server
echo "ok: a restarted agent's services are passing again" >&2
