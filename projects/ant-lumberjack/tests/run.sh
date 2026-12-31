#!/bin/bash

# Runs ant-lumberjack's own tests, then every project's log metrics tests (anthill.json
# observability.log_metrics, its tests next to it as <name>.test.yaml), against ant-lumberjack's
# config as deployed.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
projects_dir="$(cd "$tests_dir/../.." && pwd)"
consul-template() { "$(git -C "$tests_dir/.." rev-parse --show-toplevel)/scripts/consul-template.sh" "$tests_dir/.." "$@"; }
rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT

"$tests_dir/../scripts/render.sh" "$rendered"

# ant-lumberjack's own labels need roles.yaml, which consul-template renders from this host's Consul
# services: a throwaway agent with ant-archive in prod on it.
free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
consul_port="$(free_port)"
consul agent -dev -node lumberjack-test -http-port "$consul_port" -dns-port -1 -grpc-port -1 -grpc-tls-port -1 \
  -serf-lan-port "$(free_port)" -serf-wan-port "$(free_port)" -server-port "$(free_port)" \
  >"$rendered/consul.log" 2>&1 &
consul_pid=$!
trap 'kill "$consul_pid" 2>/dev/null; rm -rf "$rendered"' EXIT
export CONSUL_HTTP_ADDR="127.0.0.1:$consul_port"
until consul members >/dev/null 2>&1; do sleep 0.2; done
consul services register -name ant-archive -meta role=prod >/dev/null
consul-template -once -template "$tests_dir/../roles.yaml.ctmpl:$rendered/roles.yaml" \
  >>/dev/stderr

echo "ant-lumberjack: tests/labeled.test.yaml" >>/dev/stderr
vector test "$rendered/vector.yaml" "$rendered/roles.yaml" "$tests_dir/labeled.test.yaml"

# The sink reaches an ant-sawmill serving mutual TLS by https, as this host's ant-lumberjack,
# requiring ant-sawmill's name, and Vector loads it.
echo "ant-lumberjack: sink.yaml.ctmpl over mutual TLS" >>/dev/stderr
consul services register -name ant-sawmill -port 3270 -meta role=prod -meta scheme=https >/dev/null
# Issued as spiffe-helper writes them, then published as ant-identity does on a host.
mkdir "$rendered/issued"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 \
  -subj /CN=service.ant-lumberjack.infra -keyout "$rendered/issued/key.pem" \
  -out "$rendered/issued/cert.pem" 2>/dev/null
cp "$rendered/issued/cert.pem" "$rendered/issued/roots.pem"
"$projects_dir/../scripts/ant-identity.sh" "$rendered/issued" "$rendered/tls"
SAWMILL_ROLE=prod TYPESOFANTS_TLS_DIR="$rendered/tls" consul-template -once \
  -template "$tests_dir/../sink.yaml.ctmpl:$rendered/sink.yaml" >>/dev/stderr
grep -q 'endpoint: "https://127.0.0.1:3270"' "$rendered/sink.yaml" ||
  { echo "sink.yaml doesn't reach ant-sawmill by https" >>/dev/stderr; exit 1; }
grep -q 'server_name: "service.ant-sawmill.prod"' "$rendered/sink.yaml" ||
  { echo "sink.yaml doesn't require ant-sawmill's name" >>/dev/stderr; exit 1; }
vector validate --no-environment "$rendered/vector.yaml" "$tests_dir/../docker.yaml" \
  "$rendered/roles.yaml" "$rendered/sink.yaml" >>/dev/stderr

# An ant-sawmill that isn't passing, like one whose host's Consul is restarting, is still where
# the logs go: the disk buffer holds them until it answers.
echo "ant-lumberjack: sink.yaml.ctmpl to an ant-sawmill that isn't passing" >>/dev/stderr
curl -sf -X PUT "http://$CONSUL_HTTP_ADDR/v1/agent/service/register" -d '{
  "Name": "ant-sawmill", "Port": 3270, "Meta": {"role": "prod", "scheme": "https"},
  "Check": {"CheckID": "ant-sawmill-down", "TTL": "1h", "Status": "critical"}}'
SAWMILL_ROLE=prod TYPESOFANTS_TLS_DIR="$rendered/tls" consul-template -once \
  -template "$tests_dir/../sink.yaml.ctmpl:$rendered/sink.yaml" >>/dev/stderr
grep -q 'endpoint: "https://127.0.0.1:3270"' "$rendered/sink.yaml" ||
  { echo "sink.yaml doesn't reach an ant-sawmill that isn't passing" >>/dev/stderr; exit 1; }

"$tests_dir/metrics.sh" "$rendered"
"$tests_dir/metrics_tls.sh" "$rendered"

# The entries the journal source keeps, read by the Vector that deploys, in a container.
"$tests_dir/journald.sh"

for manifest in "$projects_dir"/*/anthill.json; do
  log_metrics="$(jq -r '.observability.log_metrics // empty' "$manifest")"
  if [[ -z "$log_metrics" ]]; then
    continue
  fi
  project_dir="$(dirname "$manifest")"
  echo "$(basename "$project_dir"): $log_metrics" >>/dev/stderr
  vector test "$rendered/vector.yaml" "$project_dir/$log_metrics" \
    "$project_dir/${log_metrics%.yaml}.test.yaml"
done
