#!/bin/bash

# Runs ebpf_exporter as it deploys, through its own run.sh and Makefile, as root in an Ubuntu 22.04
# container like the hosts, on Docker's own kernel. Every vmalloc area is a vmap_area, from the slab
# cache /proc/slabinfo names after it: their allocations are counted by kernel stack, named by
# kallsyms. Loading the program a second time vmallocs its maps, over a MiB, which Linux 6.9 and
# later always take from the slab: smaller areas, like a new process's kernel stack, they reuse from
# their own pools, which 6.1 has none of. Freed areas wait to be purged until tens of MiB have been,
# when their vmap_areas go back to the slab: the program is loaded until frees are counted.
#
# The hosts' root has every capability; Docker's needs --privileged to load eBPF and read BTF.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="ebpf-exporter-test-$$"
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

echo "building ant-worker-ebpf-exporter for linux/$arch" >&2
make -s -C "$project_dir" release PROMETHEUS_OS=linux PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/release" >&2
# As `anthill build` packs it, executable.
install -m 755 "$project_dir/.anthill/run.sh" "$work/release/run.sh"

port="$(jq -r .ports.metrics "$project_dir/anthill.json")"

docker run -d --name "$run_id" --network none --privileged -v "$work/release:/service:ro" -w /service \
  ubuntu:22.04 sleep infinity >/dev/null
docker exec -d -e METRICS_PORT="$port" "$run_id" bash -c './run.sh > /tmp/exporter.log 2>&1'

scrape() {
  docker exec "$run_id" bash -c "exec 3<>/dev/tcp/127.0.0.1/$port \
    && printf 'GET /metrics HTTP/1.0\r\n\r\n' >&3 && cat <&3" 2>/dev/null
}

for _ in $(seq 1 100); do
  scrape >/dev/null && break
  sleep 0.2
done
scrape >/dev/null || fail "ebpf_exporter never answered: $(docker exec "$run_id" cat /tmp/exporter.log)"

# Only ant-bouncer is on the network, serving mutual TLS: ebpf_exporter listens on 127.0.0.1 alone.
# Each listening socket's local address, as /proc/net/tcp and tcp6 write it, in hex.
listening="$(docker exec "$run_id" cat /proc/net/tcp /proc/net/tcp6 |
  awk -v port="$(printf '%04X' "$port")" '$4 == "0A" && $2 ~ ":" port "$" { print $2 }')"
[[ "$listening" == "0100007F:$(printf '%04X' "$port")" ]] ||
  fail "ebpf_exporter listens on $(tr '\n' ' ' <<<"$listening")rather than 127.0.0.1 alone"

started="$SECONDS"
allocations="ebpf_exporter_slab_vmap_area_allocations_total"
frees="ebpf_exporter_slab_vmap_area_frees_total"
metrics=""
for _ in $(seq 1 40); do
  docker exec "$run_id" ./ebpf_exporter --config.dir=. --config.names=slab --config.check >/dev/null 2>&1 \
    || fail "the program doesn't load a second time"
  metrics="$(scrape || true)"
  grep -q "^$frees{" <<<"$metrics" && break
done

grep -q "^$allocations{" <<<"$metrics" \
  || fail "no allocations counted after loading the program: $(docker exec "$run_id" cat /tmp/exporter.log)"
stack="$(grep -m1 "^$allocations{.*alloc_vmap_area" <<<"$metrics" || true)"
[[ -n "$stack" ]] || fail "no allocation's stack names alloc_vmap_area: $(grep -m1 "^$allocations{" <<<"$metrics")"
awk -v v="$(awk '{print $NF}' <<<"$stack")" 'BEGIN { exit !(v > 0) }' || fail "alloc_vmap_area's stack counts nothing: $stack"
# The stack starts at the allocation, not in the eBPF program or the tracepoint that ran it.
# Frames are newlines in the label, which the metrics' text escapes as \n.
kstack="$(sed -E 's/.*kstack="([^"]*)".*/\1/' <<<"$stack")"
first="${kstack%%\\n*}"
[[ "$first" == kmem_cache_alloc* ]] || fail "the stack starts at $first, not the allocation: $stack"

# A free is counted under its own stack, which starts where it's freed.
freed="$(grep -m1 "^$frees{" <<<"$metrics" || true)"
[[ -n "$freed" ]] || fail "no frees counted after 40 loads of the program"
kstack="$(sed -E 's/.*kstack="([^"]*)".*/\1/' <<<"$freed")"
first="${kstack%%\\n*}"
[[ "$first" == kmem_cache_free ]] || fail "the free's stack starts at $first, not the free: $freed"

# Frees the frees counter misses are counted apart, by watching every kfree too.
for program in kmem_cache_alloc kmem_cache_free kfree; do
  grep -q "^ebpf_exporter_ebpf_program_info{.*program=\"$program\"" <<<"$metrics" \
    || fail "no $program program attached: $(grep '^ebpf_exporter_ebpf_program_info' <<<"$metrics")"
done

# OpenTelemetry's batch of traces goes out each 5s, to a collector no host has.
sleep "$((started + 6 > SECONDS ? started + 6 - SECONDS : 0))"
if docker exec "$run_id" grep -q 'traces export' /tmp/exporter.log; then
  fail "it exports traces: $(docker exec "$run_id" grep -m1 'traces export' /tmp/exporter.log)"
fi

echo "ant-worker-ebpf-exporter: ok" >&2
