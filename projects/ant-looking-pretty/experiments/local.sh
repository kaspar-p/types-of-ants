#!/bin/bash
# The laptop's ship.sh and variant.sh, against the laptop's own ant-on-the-web
# (`ah dev ant-matchmaker`, then `ah dev ant-on-the-web --release`):
#   local.sh build <checkout> <dir>         builds the checkout's standalone server into <dir>
#   local.sh run <dir> <label> [node opts]  runs it on 3297, benches its home page, and stops it
# Its numbers are the M-series laptop's, several times the hosts' speed and not in the same
# proportions: they find what to try, and antworker002 (ship.sh, variant.sh) says what it's worth.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
case "$1" in
  build)
    src="$2"
    dir="$3"
    (cd "$src" && npm run build:standalone >/dev/null 2>&1) || {
      echo "build of $src failed" >&2
      exit 1
    }
    rm -rf "$dir" && mkdir -p "$dir"
    cp -R "$src/.next/standalone/." "$dir/"
    echo "built $dir"
    ;;
  run)
    dir="$2"
    name="$3"
    shift 3
    cd "$dir" || exit 1
    # A server left on these ports would answer in place of this one.
    if lsof -nP -iTCP:3297 -iTCP:3298 -sTCP:LISTEN >/dev/null; then
      echo "3297 or 3298 is already serving: stop it first" >&2
      exit 1
    fi
    env -i PATH="$PATH" HOME="$HOME" NODE_ENV=production HOSTNAME=127.0.0.1 PORT=3297 \
      METRICS_PORT=3298 TYPESOFANTS_ENV=dev NEXT_PUBLIC_TYPESOFANTS_ENV=dev VERSION=local \
      KEEP_ALIVE_TIMEOUT=65000 node "$@" ./server.js >"$dir/log.$name" 2>&1 &
    pid=$!
    for _ in $(seq 1 100); do
      curl -sf -o /dev/null http://127.0.0.1:3298/metrics && break
      sleep 0.1
    done
    echo "$name: $(node "$here/bench.mjs" http://127.0.0.1:3297${BENCH_PATH:-/} "${COUNT:-200}" "${GAP:-100}" \
      "$dir/samples.$name.json")"
    kill -INT "$pid"
    wait "$pid" 2>/dev/null || true
    ;;
  *)
    echo "local.sh build <checkout> <dir> | run <dir> <label> [node options...]" >&2
    exit 2
    ;;
esac
