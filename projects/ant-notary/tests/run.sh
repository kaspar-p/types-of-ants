#!/bin/bash

# Runs spire-server as it deploys, through its own Makefile, run.sh and server.conf, as root in an
# Ubuntu 22.04 container like the hosts, with a test root as its three secrets and a Postgres
# beside it on loopback as its datastore, as ant-notary-db is on its host, found at the port a
# Consul beside it has for it, never another environment's. Checks it answers its
# health check and serves its metrics, signs its intermediate with the root, and hands out only the
# root as the bundle; and that it refuses to start without a root.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="ant-notary-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id-consul" "$run_id-db" "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-notary for linux/$arch" >&2
make -s -C "$project_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/release" >&2
# As `anthill build` packs it, executable.
install -m 755 "$project_dir/.anthill/run.sh" "$work/release/run.sh"

port="$(jq -r .ports.primary "$project_dir/anthill.json")"
metrics_port="$(jq -r .ports.metrics "$project_dir/anthill.json")"

# The secrets as ant-host-agent writes them, one file each.
secrets="$work/secrets"
mkdir -p "$secrets"
printf typesofants >"$secrets/ant_notary_db_db.secret"
printf notary-q7x2k9 >"$secrets/ant_notary_db_user.secret"
printf test-password >"$secrets/ant_notary_db_password.secret"
openssl ecparam -name prime256v1 -genkey -noout |
  openssl pkcs8 -topk8 -nocrypt -out "$secrets/notary_root_key.secret"
openssl req -x509 -new -key "$secrets/notary_root_key.secret" -sha256 -days 1 \
  -subj "/O=typesofants/CN=ant-notary test root" \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -addext "subjectKeyIdentifier=hash" -out "$secrets/notary_root_certificate.secret" 2>/dev/null
cp "$secrets/notary_root_certificate.secret" "$secrets/notary_roots.secret"
chmod -R a+rX "$work"

docker run -d --name "$run_id-db" -e POSTGRES_DB=typesofants -e POSTGRES_USER=notary-q7x2k9 \
  -e POSTGRES_PASSWORD=test-password postgres:18 >/dev/null
for _ in $(seq 1 150); do
  docker exec "$run_id-db" pg_isready -h 127.0.0.1 -q 2>/dev/null && break
  sleep 0.2
done

# Consul as ant-matchmaker's agent is on each host, ant-notary-db registered with it as
# ant-host-agent registers it, and beta's on another port, which isn't ant-notary's.
docker run -d --name "$run_id-consul" --network "container:$run_id-db" hashicorp/consul:1.20.0 \
  agent -dev -node notary-test >/dev/null
consul() { docker exec "$run_id-consul" consul "$@"; }
for _ in $(seq 1 150); do
  consul members >/dev/null 2>&1 && break
  sleep 0.2
done
consul services register -id ant-notary-db -name ant-notary-db -port 5432 -meta role=prod >/dev/null
consul services register -id ant-notary-db-beta -name ant-notary-db -port 1 -meta role=beta >/dev/null

start() { # <secrets dir>
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  docker run -d --name "$run_id" --network "container:$run_id-db" \
    -v "$work/release:/service:ro" -v "$1:/secrets:ro" -w /service \
    -e PORT="$port" -e METRICS_PORT="$metrics_port" -e PERSIST_DIR=/persist \
    -e TYPESOFANTS_SECRET_DIR=/secrets -e TYPESOFANTS_ENV=prod -e ANT_MATCHMAKER_HTTP_PORT=8500 \
    ubuntu:22.04 ./run.sh >/dev/null
}
server() { docker exec "$run_id" /service/spire-server "$@" -socketPath /persist/admin/api.sock; }

start "$secrets"
for _ in $(seq 1 150); do
  server healthcheck >/dev/null 2>&1 && break
  sleep 0.2
done
server healthcheck >/dev/null || fail "spire-server isn't healthy: $(docker logs "$run_id" 2>&1 | tail -20)"

grep -q '^spire_server_' <<<"$(docker exec "$run_id-db" bash -c "exec 3<>/dev/tcp/127.0.0.1/$metrics_port \
  && printf 'GET /metrics HTTP/1.0\r\n\r\n' >&3 && cat <&3")" ||
  fail "spire-server serves no spire_server_ metrics on $metrics_port"

root_ski="$(openssl x509 -in "$secrets/notary_roots.secret" -noout -ext subjectKeyIdentifier |
  tail -1 | tr -d ' :' | tr 'A-F' 'a-f')"
grep -q "Upstream authority Subject Key ID: $root_ski" <<<"$(server localauthority x509 show)" ||
  fail "the intermediate isn't signed by the root: $(server localauthority x509 show)"

server bundle show >"$work/bundle.pem"
[[ "$(grep -c 'BEGIN CERTIFICATE' "$work/bundle.pem")" == 1 ]] || fail "the bundle isn't one certificate"
[[ "$(openssl x509 -in "$work/bundle.pem" -noout -fingerprint -sha256)" == \
  "$(openssl x509 -in "$secrets/notary_roots.secret" -noout -fingerprint -sha256)" ]] ||
  fail "the bundle isn't the root"

no_root="$work/no-root"
mkdir -p "$no_root"
cp "$secrets"/ant_notary_db_*.secret "$no_root/"
chmod -R a+rX "$no_root"
start "$no_root"
for _ in $(seq 1 50); do
  [[ "$(docker inspect -f '{{.State.Running}}' "$run_id")" == false ]] && break
  sleep 0.2
done
[[ "$(docker inspect -f '{{.State.Running}}' "$run_id")" == false ]] || fail "spire-server ran without a root"
grep -q "unable to load upstream CA" <<<"$(docker logs "$run_id" 2>&1)" ||
  fail "spire-server stopped for another reason: $(docker logs "$run_id" 2>&1 | tail -5)"

echo "ok" >&2
