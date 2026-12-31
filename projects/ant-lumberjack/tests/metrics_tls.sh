#!/bin/bash

# With an identity, ant-lumberjack serves its /metrics over mutual TLS: to a certificate from the
# roots, like ant-monitor's, and to nothing else. vector.yaml.ctmpl rendered as this host's
# ant-lumberjack, with the roles.yaml in the directory $1.

set -euo pipefail

rendered="$1"
project_dir="$(cd "$(dirname "$0")/.." && pwd)"
consul-template() { "$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/consul-template.sh" "$project_dir" "$@"; }
work="$(mktemp -d)"
vector_pid=""
cleanup() {
  if [[ -n "$vector_pid" ]]; then
    kill "$vector_pid" 2>/dev/null || true
  fi
  rm -rf "${work:?}"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# A root, the service's certificate and Prometheus's, as ant-notary issues them.
issue() {
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$1" \
    -keyout "$2/key.pem" -out "$work/$1.csr" 2>/dev/null
  printf 'subjectAltName=DNS:%s\n' "$1" >"$work/$1.ext"
  openssl x509 -req -in "$work/$1.csr" -CA "$work/root.pem" -CAkey "$work/root.key" \
    -set_serial "$RANDOM" -days 1 -extfile "$work/$1.ext" -out "$2/cert.pem" 2>/dev/null
  cp "$work/root.pem" "$2/roots.pem"
}
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=root \
  -keyout "$work/root.key" -out "$work/root.pem" 2>/dev/null
mkdir "$work/issued" "$work/monitor"
issue service.ant-lumberjack.infra "$work/issued"
"$project_dir/../../scripts/ant-identity.sh" "$work/issued" "$work/tls"
issue service.ant-monitor.infra "$work/monitor"

port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])')"
mkdir -p "$work/vector"
PERSIST_DIR="$work" METRICS_PORT="$port" TYPESOFANTS_TLS_DIR="$work/tls" consul-template -once \
  -template "$project_dir/vector.yaml.ctmpl:$work/vector.yaml" >/dev/null
sed -i.bak -e "s|^data_dir: .*|data_dir: \"$work/vector\"|" "$work/vector.yaml"

cat >"$work/logs.yaml" <<'LOGS'
sources:
  logs_test:
    type: demo_logs
    format: shuffle
    count: 1
    lines: ['{"message": "line"}']
    decoding:
      codec: json
LOGS

vector --quiet --config "$work/vector.yaml" --config "$rendered/roles.yaml" \
  --config "$work/logs.yaml" >"$work/vector.log" 2>&1 &
vector_pid=$!

scrape() {
  curl -s -o /dev/null -w '%{http_code}' --cacert "$work/root.pem" \
    --resolve "service.ant-lumberjack.infra:$port:127.0.0.1" "$@" \
    "https://service.ant-lumberjack.infra:$port/metrics" || true
}

status=""
for _ in $(seq 1 100); do
  status="$(scrape --cert "$work/monitor/cert.pem" --key "$work/monitor/key.pem")"
  if [[ "$status" == 200 ]]; then
    break
  fi
  sleep 0.2
done
[[ "$status" == 200 ]] || fail "ant-monitor's scrape got $status: $(cat "$work/vector.log")"

status="$(scrape)"
[[ "$status" == 000 ]] || fail "a scrape without a certificate got $status"
plain="$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/metrics" || true)"
[[ "$plain" != 200 ]] || fail "a plaintext scrape got 200"

echo "ant-lumberjack: metrics over mutual TLS" >&2
