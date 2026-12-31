#!/bin/bash

# ant-matchmaker with its certificate (TYPESOFANTS_TLS_DIR, as ant-host-agent starts it) serves its
# API over mutual TLS on the host's private address, to callers with a certificate from the roots,
# and plain HTTP on 127.0.0.1 alone, both on its one port. It serves a certificate ant-identity
# publishes without restarting. Without a certificate, as installed by hand on a new
# host before its ant-notary-agent has one, it serves 127.0.0.1 alone. Runs the Consul the fleet
# runs, a server of its own, with certificates made here.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

work="$(mktemp -d)"
consul_pid=""
trap 'kill "$consul_pid" 2>/dev/null; wait "$consul_pid" 2>/dev/null; rm -rf "$work"' EXIT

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

# A root, and certificates from it naming each identity, like ant-notary's.
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=root \
  -keyout "$work/root.key" -out "$work/roots.pem" 2>/dev/null
certificate() {
  local name="$1" out="$2"
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$name" \
    -keyout "$out.key" -out "$out.csr" 2>/dev/null
  openssl x509 -req -in "$out.csr" -CA "$work/roots.pem" -CAkey "$work/root.key" -CAcreateserial \
    -days 1 -extfile <(echo "subjectAltName=DNS:$name") -out "$out.pem" 2>/dev/null
}
server=service.ant-matchmaker.infra
certificate "$server" "$work/server"
certificate user.test "$work/person"

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
port="$(free_port)"
mkdir "$work/secrets"
echo "encrypt = \"$(head -c 32 /dev/urandom | base64)\"" >"$work/secrets/consul_gossip_encryption_key.secret"

# Starts ant-matchmaker as ant-host-agent does, with the certificate in $1 when given.
start() {
  rm -rf "$work/persist"
  (
    cd "$work/build"
    BIN=./consul PERSIST_DIR="$work/persist" TYPESOFANTS_SECRET_DIR="$work/secrets" \
      TYPESOFANTS_TLS_DIR="${1:-}" ANT_MATCHMAKER_HTTP_PORT="$port" \
      ANT_MATCHMAKER_GOSSIP_PORT="$(free_port)" ANT_MATCHMAKER_SERVER_PORT="$(free_port)" \
      ANT_MATCHMAKER_SERVER_FLAGS="-server -bootstrap-expect=1 -node=tls-test" \
      ANT_MATCHMAKER_RETRY_JOIN_FLAGS="" \
      exec "$project_dir/.anthill/run.sh"
  ) >"$work/consul.log" 2>&1 &
  consul_pid=$!
  for _ in $(seq 100); do
    curl -sf -o /dev/null "http://127.0.0.1:$port/v1/status/leader" && return
    sleep 0.1
  done
  cat "$work/consul.log" >&2
  fail "Consul didn't answer on 127.0.0.1:$port"
}
stop() {
  kill "$consul_pid"
  wait "$consul_pid" 2>/dev/null || true
}

# The private address Consul gossips on, where the rest of the fleet reaches it.
private_address() {
  curl -sf "http://127.0.0.1:$port/v1/agent/self" | jq -r .Member.Addr
}

# The HTTP status of $1 on the private address over mutual TLS as $2, or 000 for a refused handshake.
https_status() {
  local path="$1" identity="${2:-}"
  local args=(-s -o /dev/null -w '%{http_code}' --max-time 5 --cacert "$work/roots.pem"
    --connect-to "$server:$port:$address:$port")
  [[ -n $identity ]] && args+=(--cert "$identity.pem" --key "$identity.key")
  curl "${args[@]}" "https://$server:$port$path" || true
}

# The serial of the certificate the private address serves.
served_serial() {
  echo | openssl s_client -connect "$address:$port" -servername "$server" \
    -cert "$work/person.pem" -key "$work/person.key" -CAfile "$work/roots.pem" 2>/dev/null |
    openssl x509 -noout -serial
}

# Issued as spiffe-helper writes them, then published as ant-identity does on a host.
publish() {
  mkdir -p "$work/issued"
  cp "$work/roots.pem" "$work/issued/roots.pem"
  cp "$1.pem" "$work/issued/cert.pem"
  cp "$1.key" "$work/issued/key.pem"
  "$project_dir/../../scripts/ant-identity.sh" "$work/issued" "$work/tls"
}
publish "$work/server"
start "$work/tls"
address="$(private_address)"

[[ "$(https_status /v1/status/leader "$work/person")" == 200 ]] ||
  fail "a caller with a certificate from the roots got no answer over mutual TLS on $address"
echo "ok: a caller with a certificate is answered over mutual TLS on $address" >&2

[[ "$(https_status /v1/status/leader)" == 000 ]] ||
  fail "a caller without a certificate was answered on $address"
echo "ok: a caller without a certificate is refused" >&2

[[ "$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "http://$address:$port/v1/status/leader" || true)" != 200 ]] ||
  fail "plain HTTP was answered on $address"
echo "ok: plain HTTP isn't answered on $address" >&2

[[ "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$port/v1/status/leader")" == 200 ]] ||
  fail "plain HTTP on 127.0.0.1 wasn't answered"
echo "ok: plain HTTP is answered on 127.0.0.1" >&2

# A renewal: the files link to a new generation.
certificate "$server" "$work/renewed"
publish "$work/renewed"
renewed="$(openssl x509 -in "$work/renewed.pem" -noout -serial)"
for _ in $(seq 50); do
  [[ "$(served_serial)" == "$renewed" ]] && break
  sleep 0.2
done
[[ "$(served_serial)" == "$renewed" ]] || fail "still serving the old certificate after a new one was published"
echo "ok: a renewed certificate is served without a restart" >&2
stop

start
address="$(private_address)"
curl -s -o /dev/null --max-time 5 "http://$address:$port/v1/status/leader" &&
  fail "without a certificate, $address was answered"
[[ "$(https_status /v1/status/leader "$work/person")" == 000 ]] ||
  fail "without a certificate, $address answered over TLS"
echo "ok: without a certificate, only 127.0.0.1 is answered" >&2
stop
