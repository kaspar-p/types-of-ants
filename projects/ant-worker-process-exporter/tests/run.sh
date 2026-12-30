#!/bin/bash

# Runs process-exporter as it deploys, through its own run.sh and Makefile, as root in an Ubuntu
# 22.04 container like the hosts. Another user's program, `antsleeper`, is its own group named after
# its command, with its memory and the bytes it writes: /proc/<pid>/io is only readable by the
# process's user or root. Threads aren't their own series.
#
# The hosts' root has every capability, Docker's lacks SYS_PTRACE, which another user's
# /proc/<pid>/io needs. process-exporter counts a program's I/O from when it first sees it, so
# antsleeper, a copy of bash, keeps writing with its builtins, its children would be groups of
# their own.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="process-exporter-test-$$"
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

echo "building ant-worker-process-exporter for linux/$arch" >&2
make -s -C "$project_dir" release PROMETHEUS_OS=linux PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/release" >&2
# As `anthill build` packs it, executable.
install -m 755 "$project_dir/.anthill/run.sh" "$work/release/run.sh"

port="$(jq -r .ports.metrics "$project_dir/anthill.json")"

docker run -d --name "$run_id" --network none --cap-add SYS_PTRACE -v "$work/release:/service:ro" -w /service \
  ubuntu:22.04 sleep infinity >/dev/null

docker exec "$run_id" cp /bin/bash /tmp/antsleeper
docker exec -d -e METRICS_PORT="$port" "$run_id" ./run.sh
# A MiB each half second, waiting on a pipe nothing writes to.
docker exec -d -u nobody "$run_id" /tmp/antsleeper -c \
  'mkfifo /tmp/pause && exec 3<>/tmp/pause
   while :; do printf "%*s" 1048576 "" >>/tmp/written; read -t 0.5 -u 3 || true; done'

scrape() {
  docker exec "$run_id" bash -c "exec 3<>/dev/tcp/127.0.0.1/$port \
    && printf 'GET /metrics HTTP/1.0\r\n\r\n' >&3 && cat <&3" 2>/dev/null
}

group() { grep "^namedprocess_namegroup_$1{.*groupname=\"antsleeper\"" <<<"$metrics" || true; }

# Until antsleeper's group has counted 8MiB written, or 20s.
metrics=""
for _ in $(seq 1 100); do
  metrics="$(scrape || true)"
  if awk -v v="$(group write_bytes_total | awk '{print $2}')" 'BEGIN { exit !(v >= 8 * 1024 * 1024) }'; then
    break
  fi
  sleep 0.2
done

[[ -n "$(group num_procs)" ]] || fail "antsleeper isn't its own group: $(grep -o 'groupname="[^"]*"' <<<"$metrics" | sort -u | tr '\n' ' ')"
[[ "$(group num_procs | awk '{print $2}')" == "1" ]] || fail "antsleeper's group isn't one process: $(group num_procs)"

resident="$(group memory_bytes | grep 'memtype="resident"' | awk '{print $2}')"
awk -v v="$resident" 'BEGIN { exit !(v > 0) }' || fail "antsleeper has no resident memory: $resident"

written="$(group write_bytes_total | awk '{print $2}')"
awk -v v="$written" 'BEGIN { exit !(v >= 8 * 1024 * 1024) }' \
  || fail "antsleeper writes a MiB each half second as nobody, its group counts $written bytes after 20s"

if grep -q '^namedprocess_namegroup_thread_' <<<"$metrics"; then
  fail "threads are their own series: $(grep -m1 '^namedprocess_namegroup_thread_' <<<"$metrics")"
fi

echo "ant-worker-process-exporter: ok" >&2

"$(git -C "$project_dir" rev-parse --show-toplevel)/scripts/exporter-mtls-test.sh" "$project_dir"
