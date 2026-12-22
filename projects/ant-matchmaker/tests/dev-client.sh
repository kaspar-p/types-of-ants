#!/bin/bash

# `ah dev ant-matchmaker client` binds the laptop's tailnet address when Tailscale is up, so the
# servers gossip back to it from off the LAN too, and its RPCs to them leave from an address the
# tailnet carries. It leaves Consul to pick the private address when Tailscale isn't up. Fakes of
# `tailscale` and `consul` on PATH stand in for the real ones: consul prints the arguments it was
# started with.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
dev_sh="$tests_dir/../.anthill/dev.sh"

fakes="$(mktemp -d)"
trap 'rm -rf "$fakes"' EXIT

cat >"$fakes/consul" <<'FAKE'
#!/bin/bash
echo "$@"
FAKE

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# dev.sh's environment, as `ah dev` gives it from secrets/dev/build.cfg.
client() {
  PATH="$1:$PATH" ANT_MATCHMAKER_CLIENT_HTTP_PORT=9990 ANT_MATCHMAKER_CLIENT_GOSSIP_PORT=13991 \
    ANT_MATCHMAKER_CLIENT_SERVER_PORT=13992 "$dev_sh" client 2>/dev/null
}

mkdir "$fakes/up" "$fakes/down"
cp "$fakes/consul" "$fakes/up/consul"
cp "$fakes/consul" "$fakes/down/consul"
cat >"$fakes/up/tailscale" <<'FAKE'
#!/bin/bash
[[ "$*" == "ip -4" ]] && echo 100.64.0.7
FAKE
# Installed but logged out: `tailscale ip` fails.
cat >"$fakes/down/tailscale" <<'FAKE'
#!/bin/bash
echo "not logged in" >&2
exit 1
FAKE
chmod +x "$fakes"/*/consul "$fakes"/*/tailscale

args="$(client "$fakes/up")"
[[ " $args " == *" -bind=100.64.0.7 "* ]] || fail "with Tailscale up, consul ran with: $args"
echo "ok: with Tailscale up, the client binds its tailnet address" >&2

args="$(client "$fakes/down")"
[[ " $args " != *" -bind"* && " $args " != *" -advertise"* ]] ||
  fail "with Tailscale down, consul ran with: $args"
echo "ok: with Tailscale down, Consul picks the address itself" >&2
