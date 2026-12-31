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

# Returns once agent $1 logs a line matching $2, from the start of its log, as it's written.
until_logged() {
  local name="$1" pattern="$2"
  timeout 60 sh -c "tail -n +1 -F '$work/$name.log' 2>/dev/null | grep -qm1 -- '$pattern'" ||
    { cat "$work/$name.log" >&2; fail "$name never logged: $pattern"; }
}

# Consul's answer at $1, the server's API, each time it changes: a blocking query returns as soon
# as its index moves past the one given, and at most after its wait. Reads them until jq's $2
# holds of one, printing each answer's line to $3 when given.
until_consul() {
  local path="$1" filter="$2" out="${3:-/dev/null}" index=0 separator='?' body
  # The watcher queries alongside the test, each in its own shell.
  local headers; headers="$(mktemp "$work/headers.XXXXXX")"
  [[ "$path" == *\?* ]] && separator='&'
  for _ in $(seq 60); do
    body="$(curl -sf -D "$headers" \
      "http://127.0.0.1:$server_port$path${separator}index=$index&wait=5s")" ||
      fail "Consul didn't answer $path"
    echo "$body" | jq -c . >>"$out"
    jq -e "$filter" <<<"$body" >/dev/null 2>&1 && return
    index="$(tr -d '\r' <"$headers" | sed -n 's/^[Xx]-[Cc]onsul-[Ii]ndex: //p')"
    index="${index:-0}"
  done
  fail "Consul's $path never held: $filter"
}

start server "$server_port" "$server_gossip_port" "-server -bootstrap-expect=1 -node=server" ""
server_pid=$!
until_logged server "cluster leadership acquired"
address="$(curl -sf "http://127.0.0.1:$server_port/v1/agent/self" | jq -r .Member.Addr)"

start_client() {
  start client "$client_port" "$client_gossip_port" "-node=client" \
    "-retry-join=$address:$server_gossip_port"
  client_pid=$!
}
start_client
until_logged client "Synced node info"

# As ant-host-agent registers a service on its host's agent. Settled once the leader has marked
# the node alive too, or a sync still in flight can register the node again after it leaves.
curl -sf -X PUT "http://127.0.0.1:$client_port/v1/agent/service/register" \
  -d '{"Name": "ant-sawmill", "Port": 3270}' >/dev/null
until_consul "/v1/health/service/ant-sawmill?passing" 'length == 1'

# systemd stops the unit with SIGTERM. Discovery watches the catalog, so the service must never
# leave it, not even for a moment: Consul re-registers a leaving node's services in a last sync,
# which hides their removal from a single look afterwards, and leaves a node without its
# serfHealth. Every change to the catalog's ant-sawmill is read, as a blocking query returns
# on each, until the catalog marks the node failed, its serfHealth critical, as it does for a
# host that's down: discovery then knows it isn't passing.
until_consul "/v1/catalog/service/ant-sawmill" 'length == 0' "$work/catalog" &
watcher_pid=$!
kill -TERM "$client_pid"
until_consul "/v1/health/node/client" \
  'length == 0 or any(.[]; .CheckID == "serfHealth" and .Status == "critical")'
kill "$watcher_pid" 2>/dev/null || true
! grep -qx '\[\]' "$work/catalog" ||
  fail "the client's service left the catalog while its agent stopped"
[[ "$(curl -sf "http://127.0.0.1:$server_port/v1/health/node/client" | jq length)" != 0 ]] ||
  fail "the client's node left the catalog while its agent stopped"
echo "ok: a stopped agent's services stay in the catalog" >&2

start_client
until_consul "/v1/health/service/ant-sawmill?passing" 'length == 1'
echo "ok: a restarted agent's services are passing again" >&2
