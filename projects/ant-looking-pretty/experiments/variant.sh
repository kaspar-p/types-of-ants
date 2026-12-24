#!/bin/bash
# Runs a copy of beta's ant-looking-pretty on 3297 with the given node options, benches its home
# page, or BENCH_PATH, and stops it. variant.sh <name> [node options...]
set -uo pipefail
name="$1"
shift
dir=${DIR:-/home/ant/alp-prof}
cd "$dir"
env -i PATH="$PATH" HOME="$HOME" NODE_ENV=production HOSTNAME=127.0.0.1 PORT=3297 METRICS_PORT=3298 \
  TYPESOFANTS_ENV=beta NEXT_PUBLIC_TYPESOFANTS_ENV=beta ANT_MATCHMAKER_HTTP_PORT=3245 VERSION=prof \
  KEEP_ALIVE_TIMEOUT=65000 \
  /home/ant/.nvm/versions/node/current "$@" ./server.js >"$dir/log.$name" 2>&1 &
pid=$!
for _ in $(seq 1 100); do
  curl -sf -o /dev/null http://127.0.0.1:3298/metrics && break
  sleep 0.2
done
echo "$name: $(/home/ant/.nvm/versions/node/current "$dir/bench.mjs" http://127.0.0.1:3297${BENCH_PATH:-/} "${COUNT:-60}" "${GAP:-300}" "$dir/samples.$name.json")"
kill -INT "$pid"
wait "$pid" 2>/dev/null
