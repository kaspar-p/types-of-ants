#!/bin/bash

# Usage: exporter-mtls-test.sh <project-dir>. With an identity, an exporter on exporter-toolkit
# serves its /metrics over mutual TLS to ant-monitor alone: not to another certificate from the
# roots, nor to a caller without one, nor over plain HTTP. It runs as it deploys, through its own
# run.sh and Makefile, in an Ubuntu 22.04 container like the hosts, with the variables
# ant-host-agent's unit gives it.

set -euo pipefail

project_dir="$(cd "$1" && pwd)"
manifest="$project_dir/anthill.json"
project="$(jq -r .project "$manifest")"
role="$(jq -r 'if .cluster == "global_infrastructure" then "infra" else "prod" end' "$manifest")"
port="$(jq -r .ports.metrics "$manifest")"

case "$(docker info --format '{{.Architecture}}')" in
aarch64 | arm64) arch=arm64 ;;
x86_64 | amd64) arch=amd64 ;;
*) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="$project-mtls-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  rm -rf "${work:?}"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $project: $*" >&2
  exit 1
}

# A root, and certificates from it as ant-notary issues them: the name as CN and DNS name.
issue() {
  mkdir -p "$2"
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$1" \
    -keyout "$2/key.pem" -out "$work/$1.csr" 2>/dev/null
  printf 'subjectAltName=DNS:%s\n' "$1" >"$work/$1.ext"
  openssl x509 -req -in "$work/$1.csr" -CA "$work/root.pem" -CAkey "$work/root.key" \
    -set_serial "$RANDOM" -days 1 -extfile "$work/$1.ext" -out "$2/cert.pem" 2>/dev/null
  cp "$work/root.pem" "$2/roots.pem"
}
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=root \
  -keyout "$work/root.key" -out "$work/root.pem" 2>/dev/null
server="service.$project.$role"
issue "$server" "$work/tls"
issue service.ant-monitor.infra "$work/monitor"
issue service.ant-on-the-web.prod "$work/other"
# The container reads the files as the exporter's user would, whoever owns them here.
chmod -R a+rX "$work/tls"

echo "building $project for linux/$arch" >&2
make -s -C "$project_dir" release PROMETHEUS_OS=linux PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/release" >&2
# As `anthill build` packs it, executable.
install -m 755 "$project_dir/.anthill/run.sh" "$work/release/run.sh"

image="typesofants-exporter-mtls-test"
docker build --quiet --tag "$image" - >/dev/null <<'DOCKERFILE'
FROM ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends openssl && rm -rf /var/lib/apt/lists/*
DOCKERFILE

# ant-host-agent's unit: the identity's directory, the callers' names in the service's role, then
# the host's agent's, and the ports its .env sets.
docker run -d --name "$run_id" --publish "127.0.0.1::$port" -v "$work/release:/service" \
  -v "$work/tls:/tls:ro" -w /service \
  -e TYPESOFANTS_TLS_DIR=/tls \
  -e TYPESOFANTS_TLS_CALLERS="service.ant-monitor.$role,service.ant-monitor.infra,machine.test" \
  -e PERSIST_DIR=/tmp -e METRICS_PORT="$port" -e PRIMARY_PORT="$port" \
  "$image" bash -c './run.sh > /tmp/exporter.log 2>&1' >/dev/null
published="$(docker port "$run_id" "$port/tcp" | head -n1 | sed 's/.*://')"

scrape() {
  curl -s -o /dev/null -w '%{http_code}' --max-time 5 --cacert "$work/root.pem" \
    --resolve "$server:$published:127.0.0.1" "$@" "https://$server:$published/metrics" || true
}

status=""
for _ in $(seq 1 100); do
  status="$(scrape --cert "$work/monitor/cert.pem" --key "$work/monitor/key.pem")"
  [[ "$status" == 200 ]] && break
  sleep 0.2
done
[[ "$status" == 200 ]] ||
  fail "ant-monitor's scrape got $status: $(docker exec "$run_id" cat /tmp/exporter.log)"

status="$(scrape --cert "$work/other/cert.pem" --key "$work/other/key.pem")"
[[ "$status" != 200 ]] || fail "service.ant-on-the-web.prod's scrape got 200"
status="$(scrape)"
[[ "$status" != 200 ]] || fail "a scrape without a certificate got 200"
plain="$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "http://127.0.0.1:$published/metrics" || true)"
[[ "$plain" != 200 ]] || fail "a plaintext scrape got 200"

echo "$project: metrics over mutual TLS to ant-monitor alone" >&2
