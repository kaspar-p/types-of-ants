#!/bin/bash

# Runs ant-lumberjack's own tests, then every project's log metrics tests (anthill.json
# observability.log_metrics, its tests next to it as <name>.test.yaml), against ant-lumberjack's
# config as deployed.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
projects_dir="$(cd "$tests_dir/../.." && pwd)"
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

"$tests_dir/metrics.sh" "$rendered"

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
