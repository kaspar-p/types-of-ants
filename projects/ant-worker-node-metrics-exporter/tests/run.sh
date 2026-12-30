#!/bin/bash

# Runs node_exporter as it deploys, through its own run.sh and Makefile, as root in an Ubuntu 22.04
# container like the hosts. The kernel's slab caches are their own series, by cache: the
# unreclaimable slab that meminfo has only as one number, SUnreclaim, is told apart by what holds it.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="node-exporter-test-$$"
work="$(mktemp -d)"
cleanup() {
  docker rm -f "$run_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

echo "building ant-worker-node-metrics-exporter for linux/$arch" >&2
make -s -C "$project_dir" release PROMETHEUS_OS=linux PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/release" >&2
# As `anthill build` packs it, executable.
install -m 755 "$project_dir/.anthill/run.sh" "$work/release/run.sh"

port="$(jq -r .ports.metrics "$project_dir/anthill.json")"

docker run -d --name "$run_id" --network none -v "$work/release:/service:ro" -w /service \
  ubuntu:22.04 sleep infinity >/dev/null
docker exec -d -e METRICS_PORT="$port" "$run_id" ./run.sh

scrape() {
  docker exec "$run_id" bash -c "exec 3<>/dev/tcp/127.0.0.1/$port \
    && printf 'GET /metrics HTTP/1.0\r\n\r\n' >&3 && cat <&3" 2>/dev/null
}

metrics=""
for _ in $(seq 1 50); do
  metrics="$(scrape || true)"
  if grep -q '^node_exporter_build_info' <<<"$metrics"; then
    break
  fi
  sleep 0.2
done
grep -q '^node_exporter_build_info' <<<"$metrics" || fail "node_exporter never answered on $port"

grep -q '^node_scrape_collector_success{collector="slabinfo"} 1' <<<"$metrics" \
  || fail "the slabinfo collector didn't run: $(grep 'collector="slabinfo"' <<<"$metrics")"
# kmalloc caches hold most unreclaimable slab, and every kernel has them.
grep -q '^node_slabinfo_active_objects{slab="kmalloc-' <<<"$metrics" \
  || fail "no kmalloc slab cache's objects: $(grep -m3 '^node_slabinfo' <<<"$metrics")"
grep -q '^node_slabinfo_object_size_bytes{slab="kmalloc-' <<<"$metrics" \
  || fail "no kmalloc slab cache's object size"

# Pages zswap compressed into memory and read back, which pswpout and pswpin, written to and read
# from the swap device, don't count.
grep -q '^node_vmstat_zswpout ' <<<"$metrics" || fail "no zswap stores: $(grep -m3 '^node_vmstat' <<<"$metrics")"
grep -q '^node_vmstat_zswpin ' <<<"$metrics" || fail "no zswap loads"
# zswap's pool, compressed, and the pages it holds, uncompressed: procfs before v0.20.1 wrote the
# second over the first.
grep -q '^node_memory_Zswapped_bytes ' <<<"$metrics" || fail "no pages zswap holds: $(grep '^node_memory_Zswap' <<<"$metrics")"

echo "ant-worker-node-metrics-exporter: ok" >&2

"$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/exporter-mtls-test.sh" "$project_dir"
