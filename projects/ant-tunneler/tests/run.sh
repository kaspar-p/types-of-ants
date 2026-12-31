#!/bin/bash

# Hosts join the tailnet: ant-switchboard (headscale) and ant-tunneler (tailscaled) as they deploy,
# each through its own run.sh and Makefile, in Ubuntu 22.04 containers like the hosts. A test CA
# signs the switchboard's certificate. Checks each node's tags, that the router's LAN route is
# approved without anyone approving it, that the policy keeps hosts apart and lets the laptop reach
# them, that a restarted host logs back in with its pre-auth key used, and that stopping a host's
# program shuts tailscaled down all the way. Nothing at runtime may depend on Tailscale the
# company: the containers' network has no internet, they trust only the test CA, clients relay
# only through our DERP, never check for updates, and no log names Tailscale's servers.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
tunneler_dir="$(cd "$tests_dir/.." && pwd)"
switchboard_dir="$(cd "$tunneler_dir/../ant-switchboard" && pwd)"
matchmaker_dir="$(cd "$tunneler_dir/../ant-matchmaker" && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="tunneler-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id-switchboard" "$run_id-host" "$run_id-router" "$run_id-laptop" >/dev/null 2>&1 || true
  docker network rm "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-switchboard and ant-tunneler for linux/$arch" >&2
make -s -C "$switchboard_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/switchboard" >&2
make -s -C "$tunneler_dir" release HASHICORP_ARCH="$arch" BUILD_OUTPUT_DIR="$work/tunneler" >&2
make -s -C "$matchmaker_dir" release PROMETHEUS_OS=linux HASHICORP_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/matchmaker" >&2
cp "$switchboard_dir/.anthill/run.sh" "$work/switchboard/run.sh"
cp "$tunneler_dir/.anthill/run.sh" "$work/tunneler/run.sh"

switchboard="$run_id-switchboard"
port="$(jq -r .ports.primary "$switchboard_dir/anthill.json")"
metrics_port="$(jq -r .ports.metrics "$switchboard_dir/anthill.json")"
url="https://$switchboard:$port"

mkdir -p "$work/ca" "$work/switchboard-secrets"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=test ca" \
  -keyout "$work/ca/ca.key" -out "$work/ca/ca.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=$switchboard" \
  -keyout "$work/switchboard-secrets/tls_key.secret" -out "$work/switchboard.csr" 2>/dev/null
openssl x509 -req -in "$work/switchboard.csr" -CA "$work/ca/ca.pem" -CAkey "$work/ca/ca.key" \
  -CAcreateserial -days 1 -extfile <(printf 'subjectAltName=DNS:%s' "$switchboard") \
  -out "$work/switchboard-secrets/tls_cert.secret" 2>/dev/null

# Only the test CA, where Go looks on Ubuntu, so tailscaled trusts the switchboard and nothing else.
certs=(-v "$work/ca/ca.pem:/etc/ssl/certs/ca-certificates.crt:ro")

docker network create --internal "$run_id" >/dev/null

docker run -d --name "$switchboard" --network "$run_id" --platform "linux/$arch" \
  -v "$work/switchboard:/app:ro" -v "$work/switchboard-secrets:/secrets:ro" "${certs[@]}" -w /app \
  -e PERSIST_DIR=/persist -e TYPESOFANTS_SECRET_DIR=/secrets -e ANT_SWITCHBOARD_URL="$url" \
  -e PRIMARY_PORT="$port" -e METRICS_PORT="$metrics_port" \
  ubuntu:22.04 /app/run.sh >/dev/null

headscale() {
  docker exec -e HEADSCALE_UNIX_SOCKET=/persist/headscale.sock "$switchboard" \
    /app/headscale --config /app/config.yaml --force "$@"
}

for _ in $(seq 1 100); do
  headscale users list >/dev/null 2>&1 && break
  sleep 0.3
done
headscale users list >/dev/null 2>&1 || { docker logs "$switchboard" >&2; fail "headscale never came up"; }

# The laptop's user, the one the policy names.
user="$(jq -r '[.. | strings | select(test("^[A-Za-z0-9._-]+@")) | sub("@.*"; "")] | unique | .[0]' \
  "$switchboard_dir/policy.json")"
headscale users create "$user" >/dev/null
user_id="$(headscale users list -o json | jq -r --arg u "$user" '.[] | select(.name == $u) | .id')"
# Single-use, like `ah tool tailnet`'s.
preauth_key() { headscale preauthkeys create --expiration 1h -o json "$@" | jq -r .key; }

# Like a host's credstore: one directory per container, the secret named as anthill.json names it.
join() {
  local name="$1" key="$2" routes="${3:-}"
  mkdir -p "$work/$name-secrets"
  printf '%s' "$key" >"$work/$name-secrets/headscale_preauth_key.secret"
  docker run -d --name "$run_id-$name" --hostname "$name" --network "$run_id" --platform "linux/$arch" \
    --privileged -v "$work/tunneler:/app:ro" -v "$work/$name-secrets:/secrets:ro" \
    "${certs[@]}" -w /app \
    -e PERSIST_DIR=/persist -e TYPESOFANTS_SECRET_DIR=/secrets -e ANT_SWITCHBOARD_URL="$url" \
    -e ANT_TUNNELER_ADVERTISE_ROUTES="$routes" \
    ubuntu:22.04 /app/run.sh >/dev/null
}

join host "$(preauth_key --tags tag:host)"
join router "$(preauth_key --tags tag:host,tag:router)" 192.168.1.0/24
join laptop "$(preauth_key --user "$user_id")"

nodes() { headscale nodes list -o json; }
online() { nodes | jq -r --arg n "$1" '.[] | select(.given_name == $n) | .online'; }
for name in host router laptop; do
  for _ in $(seq 1 100); do
    [[ "$(online "$name")" == true ]] && break
    sleep 0.3
  done
  [[ "$(online "$name")" == true ]] || {
    docker logs "$run_id-$name" 2>&1 | tail -20 >&2
    nodes | jq -c '.[] | {given_name, online}' >&2
    fail "$name didn't join"
  }
done
echo "ok: host, router and laptop joined" >&2

tags() { nodes | jq -c --arg n "$1" '[.[] | select(.given_name == $n) | .tags // [] | .[]] | sort'; }
[[ "$(tags host)" == '["tag:host"]' ]] || fail "host is tagged $(tags host)"
[[ "$(tags router)" == '["tag:host","tag:router"]' ]] || fail "router is tagged $(tags router)"
[[ "$(tags laptop)" == '[]' ]] || fail "laptop is tagged $(tags laptop)"
echo "ok: tags come from the keys" >&2

approved() { nodes | jq -c --arg n router '.[] | select(.given_name == $n) | .approved_routes // []'; }
for _ in $(seq 1 50); do
  [[ "$(approved)" == '["192.168.1.0/24"]' ]] && break
  sleep 0.3
done
[[ "$(approved)" == '["192.168.1.0/24"]' ]] || fail "router's approved routes are $(approved)"
echo "ok: the router's LAN route is approved by the policy" >&2

region_id="$(awk '/^ *region_id:/ { print $2 }' "$switchboard_dir/config.yaml")"
for name in host router laptop; do
  regions="$(docker exec "$run_id-$name" /app/tailscale --socket=/persist/tailscaled.sock \
    debug derp-map | jq -c '[.Regions | keys[] | tonumber]')"
  [[ "$regions" == "[$region_id]" ]] || fail "$name relays through DERP regions $regions"
  prefs="$(docker exec "$run_id-$name" /app/tailscale --socket=/persist/tailscaled.sock debug prefs)"
  [[ "$(jq -c .AutoUpdate <<<"$prefs")" == '{"Check":false,"Apply":false}' ]] ||
    fail "$name checks for updates: $(jq -c .AutoUpdate <<<"$prefs")"
  if [[ "$name" != laptop ]]; then
    [[ "$(jq -c '{CorpDNS, RouteAll}' <<<"$prefs")" == '{"CorpDNS":false,"RouteAll":false}' ]] ||
      fail "$name takes the tailnet's DNS or routes: $(jq -c '{CorpDNS, RouteAll}' <<<"$prefs")"
  fi
done
[[ "$(docker exec "$run_id-router" /app/tailscale --socket=/persist/tailscaled.sock debug prefs |
  jq -c .AdvertiseRoutes)" == '["192.168.1.0/24"]' ]] || fail "the router doesn't advertise its LAN"
echo "ok: clients relay only through our DERP, never check for updates, and hosts keep their DNS and routes" >&2

# Each node's peers are the nodes the policy lets it talk to, either way.
peers() {
  docker exec "$run_id-$1" /app/tailscale --socket=/persist/tailscaled.sock status --json |
    jq -c '[.Peer // {} | .[] | .HostName] | sort'
}
for _ in $(seq 1 50); do
  [[ "$(peers laptop)" == '["host","router"]' ]] && break
  sleep 0.3
done
[[ "$(peers laptop)" == '["host","router"]' ]] || fail "laptop's peers are $(peers laptop)"
[[ "$(peers host)" == '["laptop"]' ]] || fail "host's peers are $(peers host)"
[[ "$(peers router)" == '["laptop"]' ]] || fail "router's peers are $(peers router)"
echo "ok: the laptop reaches every host, and hosts don't reach each other" >&2

# Consul gossips over the LAN, never the tailnet: with tailscaled up, ant-matchmaker's bind_addr
# still picks the host's LAN address, on the router with its route too.
bind_template="$(sed -n 's/^bind_addr *= *"\(.*\)"$/\1/p' "$matchmaker_dir/consul.hcl" | sed 's/\\"/"/g')"
[[ -n "$bind_template" ]] || fail "no bind_addr in ant-matchmaker's consul.hcl"
for name in host router; do
  container="$run_id-$name"
  lan="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$container")"
  docker cp "$work/matchmaker/consul" "$container:/tmp/consul"
  # Its first lines say where it bound; the agent itself stops with the container.
  bound="$(grep -m1 -oE 'Cluster Addr: [0-9.]+' < <(docker exec "$container" timeout 20 \
    /tmp/consul agent -dev -bind "$bind_template" -client 127.0.0.1 -data-dir /tmp/consul-data 2>&1) |
    sed 's/Cluster Addr: //')" || true
  [[ "$bound" == "$lan" ]] || fail "$name's Consul binds ${bound:-nothing}, not its LAN address $lan"
done
echo "ok: Consul binds the LAN address with tailscaled up" >&2

# The key is only for the first login: the host's state logs it back in, at the same address, with
# the used key still its secret, as every deploy after the first ships it.
address_before="$(nodes | jq -r '.[] | select(.given_name == "host") | .ip_addresses[0]')"
docker restart "$run_id-host" >/dev/null
for _ in $(seq 1 100); do
  docker exec "$run_id-host" /app/tailscale --socket=/persist/tailscaled.sock status >/dev/null 2>&1 && break
  sleep 0.3
done
docker exec "$run_id-host" /app/tailscale --socket=/persist/tailscaled.sock status >/dev/null 2>&1 || {
  docker logs "$run_id-host" >&2
  fail "host didn't log back in after a restart"
}
[[ "$(nodes | jq 'length')" == 3 ]] || fail "the restarted host registered again: $(nodes | jq -c '[.[].given_name]')"
address_after="$(nodes | jq -r '.[] | select(.given_name == "host") | .ip_addresses[0]')"
[[ "$address_before" == "$address_after" ]] || fail "host moved from $address_before to $address_after"
echo "ok: a restarted host logs back in with its key used, at $address_after" >&2

# Stopping the service signals its program alone, as systemd stops every unit: tailscaled shuts
# down all the way, taking its routes with it, before the service ends. tailscaled's last line
# says it got there.
docker kill --signal TERM "$run_id-host" >/dev/null
for _ in $(seq 1 50); do
  [[ "$(docker inspect -f '{{.State.Running}}' "$run_id-host")" == false ]] && break
  sleep 0.1
done
[[ "$(docker inspect -f '{{.State.Running}}' "$run_id-host")" == false ]] ||
  fail "host kept running 5 seconds after its program was told to stop"
[[ "$(docker logs --tail 1 "$run_id-host" 2>&1)" == *"logger closing down" ]] ||
  fail "tailscaled didn't finish shutting down: $(docker logs --tail 3 "$run_id-host" 2>&1)"
echo "ok: a host's tailscaled shuts down all the way when its program is told to stop" >&2

# With no internet every attempt fails at its name's lookup, and is logged with it. A bare mention is
# a link in a warning, like tailscaled's https://tailscale.com/s/ip-forwarding.
for name in switchboard host router laptop; do
  if contacts="$(docker logs "$run_id-$name" 2>&1 | grep -Eo 'lookup [a-z0-9.-]*tailscale\.(com|io)' | sort -u)"; then
    fail "$name contacted Tailscale: $(tr '\n' ' ' <<<"$contacts")"
  fi
done
echo "ok: nothing contacted Tailscale" >&2
