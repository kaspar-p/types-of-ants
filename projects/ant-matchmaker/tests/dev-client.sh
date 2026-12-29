#!/bin/bash

# `ah dev ant-matchmaker client` binds the laptop's tailnet address when Tailscale is up, so the
# servers gossip back to it from off the LAN too, and its RPCs to them leave from an address the
# tailnet carries. It leaves Consul to pick the private address when Tailscale isn't up. It joins
# with prod's gossip key, decrypted by `ah tool secret read` into a file that's gone once Consul
# answers. Fakes of `tailscale`, `make`, `ah` and `curl` on PATH stand in for the real ones: make
# builds a fake `consul`, which prints the arguments it was started with.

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
  PATH="$1:$PATH" PERSIST_DIR="$1/persist" ANT_MATCHMAKER_CLIENT_HTTP_PORT=9990 \
    ANT_MATCHMAKER_CLIENT_GOSSIP_PORT=13991 ANT_MATCHMAKER_CLIENT_SERVER_PORT=13992 \
    "$dev_sh" client 2>/dev/null
}

cat >"$fakes/ah" <<'FAKE'
#!/bin/bash
[[ "$*" == "tool secret read prod consul_gossip_encryption_key" ]] && echo 'encrypt = "gossip"'
FAKE
cat >"$fakes/make" <<'FAKE'
#!/bin/bash
for arg in "$@"; do
  [[ "$arg" == BUILD_OUTPUT_DIR=* ]] && mkdir -p "${arg#*=}" && cp "$(dirname "$0")/consul" "${arg#*=}/"
done
exit 0
FAKE
# Consul answers at once.
cat >"$fakes/curl" <<'FAKE'
#!/bin/bash
exit 0
FAKE

mkdir "$fakes/up" "$fakes/down"
for dir in up down; do
  cp "$fakes/consul" "$fakes/make" "$fakes/ah" "$fakes/curl" "$fakes/$dir/"
done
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
chmod +x "$fakes"/*/*

args="$(client "$fakes/up")"
[[ " $args " == *" -bind=100.64.0.7 "* ]] || fail "with Tailscale up, consul ran with: $args"
echo "ok: with Tailscale up, the client binds its tailnet address" >&2

args="$(client "$fakes/down")"
[[ " $args " != *" -bind"* && " $args " != *" -advertise"* ]] ||
  fail "with Tailscale down, consul ran with: $args"
echo "ok: with Tailscale down, Consul picks the address itself" >&2

key_file="$(tr ' ' '\n' <<<"$args" | sed -n 's/^-config-file=\(.*consul_gossip_encryption_key\.secret\)$/\1/p')"
[[ -n "$key_file" ]] || fail "consul ran with no gossip key file: $args"
for _ in $(seq 50); do
  [[ -e "$key_file" ]] || break
  sleep 0.1
done
[[ ! -e "$key_file" ]] || fail "the decrypted gossip key outlived Consul's start: $key_file"
[[ "$key_file" != *secrets-db* ]] || fail "consul read the key from secrets-db: $key_file"
echo "ok: the gossip key is decrypted only until Consul answers" >&2
