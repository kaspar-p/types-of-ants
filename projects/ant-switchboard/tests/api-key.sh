#!/bin/bash

# api-key.sh as it runs on a host: from the release, through the install's `current` symlink, as
# root with no environment, next to a running ant-switchboard started by its run.sh. Checks that the
# key it prints works on the REST API, that it expires every other key, that it expires nothing
# when it can't print the key, and that it says so when ant-switchboard isn't running. Checks too
# that headscale's metrics are on loopback alone.

set -euo pipefail

switchboard_dir="$(cd "$(dirname "$0")/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="api-key-test-$$"
switchboard="$run_id-switchboard"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$switchboard" "$run_id-stopped" >/dev/null 2>&1 || true
  docker network rm "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

make -s -C "$switchboard_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/release" >&2
cp "$switchboard_dir/.anthill/run.sh" "$work/release/run.sh"
port="$(jq -r .ports.primary "$switchboard_dir/anthill.json")"
metrics_port="$(jq -r .ports.metrics "$switchboard_dir/anthill.json")"

mkdir -p "$work/secrets"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=$switchboard" \
  -addext "subjectAltName=DNS:$switchboard" \
  -keyout "$work/secrets/tls_key.secret" -out "$work/secrets/tls_cert.secret" 2>/dev/null

docker network create --internal "$run_id" >/dev/null

# Installed like a host's: a version directory, and `current` linking to it.
install=/home/ant/service/ant-switchboard
start='mkdir -p '"$install"' && ln -sfn /release '"$install"'/current && cd '"$install"'/current'
docker run -d --name "$switchboard" --network "$run_id" --platform "linux/$arch" \
  -v "$work/release:/release:ro" -v "$work/secrets:/secrets:ro" \
  -e PERSIST_DIR=/persist -e TYPESOFANTS_SECRET_DIR=/secrets \
  -e ANT_SWITCHBOARD_URL="https://$switchboard:$port" \
  -e PRIMARY_PORT="$port" -e METRICS_PORT="$metrics_port" \
  ubuntu:22.04 bash -c "$start && exec ./run.sh" >/dev/null

# As `ssh host sudo .../api-key.sh` runs it: root, and nothing in its environment.
api_key_sh() { docker exec "$switchboard" env -i "$install/current/api-key.sh"; }

for _ in $(seq 1 100); do
  docker exec "$switchboard" test -S /persist/headscale.sock && break
  sleep 0.2
done
docker exec "$switchboard" test -S /persist/headscale.sock || { docker logs "$switchboard" >&2; fail "headscale never came up"; }

# The REST API as `ah tool tailnet` calls it, from another container on the network.
api_status() {
  docker run --rm --network "$run_id" -v "$work/secrets/tls_cert.secret:/ca.pem:ro" curlimages/curl \
    -s -o /dev/null -w '%{http_code}' --cacert /ca.pem -H "Authorization: Bearer $1" \
    "https://$switchboard:$port/api/v1/node"
}

# Its metrics are plain HTTP: on the network, it's ant-bouncer that serves them.
docker run --rm --network "$run_id" curlimages/curl -s -o /dev/null \
  "http://$switchboard:$metrics_port/metrics" && fail "headscale serves its metrics beyond loopback"
echo "ok: its metrics are on loopback alone" >&2

first="$(api_key_sh)"
[[ "$first" == hskey-api-* ]] || fail "api-key.sh printed '$first', not a key"
[[ "$(api_status "$first")" == 200 ]] || fail "the key api-key.sh printed isn't accepted"
echo "ok: the key it prints works on the REST API" >&2

second="$(api_key_sh)"
[[ "$(api_status "$second")" == 200 ]] || fail "the second key isn't accepted"
[[ "$(api_status "$first")" == 401 ]] || fail "the first key still works after a second run"
echo "ok: it expires every other key" >&2

# A print that fails, like a redirect into a directory that isn't there, expires nothing.
docker exec "$switchboard" env -i bash -c "$install/current/api-key.sh >&-" 2>/dev/null &&
  fail "api-key.sh succeeded without printing its key"
[[ "$(api_status "$second")" == 200 ]] || fail "a run that couldn't print its key expired the old one"
echo "ok: it expires nothing when it can't print the key" >&2

docker run -d --name "$run_id-stopped" --network "$run_id" --platform "linux/$arch" \
  -v "$work/release:/release:ro" ubuntu:22.04 bash -c "$start && sleep infinity" >/dev/null
if out="$(docker exec "$run_id-stopped" env -i "$install/current/api-key.sh" 2>&1)"; then
  fail "api-key.sh succeeded with no headscale running"
fi
[[ "$out" == *ANT-ERR-196* ]] || fail "api-key.sh with no headscale said: $out"
echo "ok: it says so when ant-switchboard isn't running" >&2

grep -q "When to run it" <<<"$(docker exec "$switchboard" env -i "$install/current/api-key.sh" --help 2>&1)" ||
  fail "--help doesn't print the script's documentation"
echo "ok: --help prints its documentation" >&2
