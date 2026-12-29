#!/bin/bash

# `ah dev ant-matchmaker`, alone or as one of three nodes, is a cluster on this laptop only: it
# binds 127.0.0.1. Left to pick, Consul takes the laptop's network address, and keeps calling
# itself there after the laptop changes networks, when every lookup fails with "can't assign
# requested address". A fake `make` on PATH builds a fake `consul`, which prints the arguments it
# was started with.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
dev_sh="$tests_dir/../.anthill/dev.sh"

fakes="$(mktemp -d)"
trap 'rm -rf "$fakes"' EXIT

cat >"$fakes/consul" <<'FAKE'
#!/bin/bash
echo "$@"
FAKE
cat >"$fakes/make" <<'FAKE'
#!/bin/bash
for arg in "$@"; do
  [[ "$arg" == BUILD_OUTPUT_DIR=* ]] && mkdir -p "${arg#*=}" && cp "$(dirname "$0")/consul" "${arg#*=}/"
done
exit 0
FAKE
chmod +x "$fakes/consul" "$fakes/make"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# dev.sh's environment, as `ah dev` gives it from secrets/dev/build.cfg.
for variant in single node:1/3 node:2/3 node:3/3; do
  args="$(PATH="$fakes:$PATH" PERSIST_DIR="$fakes/persist" TYPESOFANTS_SECRET_DIR="$fakes" \
    ANT_MATCHMAKER_HTTP_PORT=3245 \
    ANT_MATCHMAKER_GOSSIP_PORT=3246 ANT_MATCHMAKER_SERVER_PORT=3247 \
    "$dev_sh" "$variant" 2>/dev/null)"
  [[ " $args " == *" -bind=127.0.0.1 "* ]] || fail "$variant: consul ran with: $args"
  echo "ok: $variant binds 127.0.0.1" >&2
done
