#!/bin/bash

# Renders ant-notary-agent's config from a throwaway Consul, as consul-template does on a host:
# the agent dials the ant-notary registered as infra, never another role's, and with none
# registered dials nowhere, so it fails until one is. One registered on loopback, as the laptop's
# Consul has dev's, it dials at LOOPBACK_HOST. Then checks spire-agent accepts the config.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"
consul-template() { "$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/consul-template.sh" "$project_dir" "$@"; }
work="$(mktemp -d)"
trap 'kill "${consul_pid:-}" 2>/dev/null; rm -rf "$work"' EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
consul_port="$(free_port)"
consul agent -dev -node notary-agent-test -http-port "$consul_port" -dns-port -1 -grpc-port -1 \
  -grpc-tls-port -1 -serf-lan-port "$(free_port)" -serf-wan-port "$(free_port)" \
  -server-port "$(free_port)" >"$work/consul.log" 2>&1 &
consul_pid=$!
export CONSUL_HTTP_ADDR="127.0.0.1:$consul_port"
until consul members >/dev/null 2>&1; do sleep 0.2; done

render() {
  PERSIST_DIR=/persist TYPESOFANTS_SECRET_DIR=/secrets METRICS_PORT=3287 \
    consul-template -once -consul-addr "$CONSUL_HTTP_ADDR" \
    -template "$project_dir/agent.conf.ctmpl:$work/agent.conf" >/dev/null 2>&1
  grep -E '^\s*server_(address|port)' "$work/agent.conf" | sed -E 's/^[[:space:]]+//' | paste -sd' ' -
}

[[ "$(render)" == 'server_address = "127.0.0.1" server_port = "1"' ]] ||
  fail "with no ant-notary, it dials [$(render)]"

consul services register -id ant-notary-prod -name ant-notary -address 10.0.0.2 -port 9999 \
  -meta role=prod >/dev/null
consul services register -id ant-notary -name ant-notary -address 10.0.0.1 -port 3285 \
  -meta role=infra >/dev/null
[[ "$(render)" == 'server_address = "10.0.0.1" server_port = "3285"' ]] ||
  fail "it dials [$(render)], not the infra ant-notary"

# One that isn't passing, like one whose host's Consul is restarting, is still dialed: starting
# the agent again to dial nowhere would only fail until it's back.
curl -sf -X PUT "http://$CONSUL_HTTP_ADDR/v1/agent/service/register" -d '{
  "ID": "ant-notary", "Name": "ant-notary", "Address": "10.0.0.1", "Port": 3285,
  "Meta": {"role": "infra"}, "Check": {"CheckID": "ant-notary-down", "TTL": "1h", "Status": "critical"}}'
[[ "$(render)" == 'server_address = "10.0.0.1" server_port = "3285"' ]] ||
  fail "an ant-notary that isn't passing isn't dialed, it dials [$(render)]"
curl -sf -X PUT "http://$CONSUL_HTTP_ADDR/v1/agent/check/deregister/ant-notary-down"

consul services register -id ant-notary -name ant-notary -address 127.0.0.1 -port 3285 \
  -meta role=infra >/dev/null
[[ "$(LOOPBACK_HOST=host.docker.internal render)" == 'server_address = "host.docker.internal" server_port = "3285"' ]] ||
  fail "with LOOPBACK_HOST, an ant-notary on loopback is dialed at [$(LOOPBACK_HOST=host.docker.internal render)]"
[[ "$(render)" == 'server_address = "127.0.0.1" server_port = "3285"' ]] ||
  fail "without LOOPBACK_HOST, an ant-notary on loopback is dialed at [$(render)]"

grep -q 'trust_bundle_path = "/secrets/notary_roots.secret"' "$work/agent.conf" ||
  fail "the trust bundle isn't the notary_roots secret"
grep -q 'port = 3287' "$work/agent.conf" || fail "metrics aren't on METRICS_PORT"
grep -q 'host = "127.0.0.1"' "$work/agent.conf" || fail "metrics aren't on loopback alone"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac
make -s -C "$project_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/release" >&2
docker run --rm -v "$work:/work:ro" ubuntu:22.04 \
  /work/release/spire-agent validate -config /work/agent.conf >/dev/null ||
  fail "spire-agent refuses the config"

echo "ok" >&2
