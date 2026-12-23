#!/bin/bash

# Which journal entries journald.yaml keeps, read by the Vector that deploys from a journal written
# with systemd-journal-remote, in an Ubuntu 22.04 container like the hosts. The test's copy of
# journald.yaml only reads the entries already there, which since_now skips, from the test's
# journal: the hosts' is the system's.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project_dir="$(cd "$tests_dir/.." && pwd)"

case "$(docker info --format '{{.Architecture}}')" in
  aarch64 | arm64) arch=arm64 rust_target=aarch64-unknown-linux-gnu ;;
  x86_64 | amd64) arch=amd64 rust_target=x86_64-unknown-linux-gnu ;;
  *) echo "no test for docker's architecture" >&2 && exit 1 ;;
esac

run_id="lumberjack-journald-test-$$"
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

echo "building ant-lumberjack for linux/$arch" >&2
make -s -C "$project_dir" release RUST_TARGET="$rust_target" HASHICORP_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$work/release" >&2

mkdir -p "$work/config"
sed -e 's/since_now: true/since_now: false/' \
  -e 's|^\(    type: journald\)$|\1\n    journal_directory: /journal|' \
  "$project_dir/journald.yaml" >"$work/config/journald.yaml"
grep -q 'journal_directory: /journal' "$work/config/journald.yaml" \
  || fail "journald.yaml's source isn't where the test points it at its journal"
cat >"$work/config/out.yaml" <<'EOF'
data_dir: /tmp/vector
sinks:
  out:
    type: file
    inputs: ["logs_journald"]
    path: /out/kept.json
    encoding:
      codec: json
EOF

# Journal export format: an entry's fields, one per line, entries apart by an empty line.
entry() {
  local message="$1"
  shift
  printf '__REALTIME_TIMESTAMP=%s\n__MONOTONIC_TIMESTAMP=1\n_BOOT_ID=%s\nMESSAGE=%s\n' \
    "$(($(date +%s) * 1000000))" "0123456789abcdef0123456789abcdef" "$message"
  printf '%s\n' "$@"
  printf '\n'
}
{
  entry "unit-info" _SYSTEMD_UNIT=apt-daily-upgrade.service _SYSTEMD_SLICE=system.slice \
    _TRANSPORT=stdout PRIORITY=6
  entry "unit-warning" _SYSTEMD_UNIT=snapd.service _SYSTEMD_SLICE=system.slice \
    _TRANSPORT=stdout PRIORITY=4
  entry "unit-error" _SYSTEMD_UNIT=logrotate.service _SYSTEMD_SLICE=system.slice \
    _TRANSPORT=stdout PRIORITY=3
  entry "unit-debug" _SYSTEMD_UNIT=systemd-networkd.service _SYSTEMD_SLICE=system.slice \
    _TRANSPORT=stdout PRIORITY=7
  entry "kernel-debug" _TRANSPORT=kernel PRIORITY=7
  entry "service-debug" _SYSTEMD_UNIT=ant-archive.service _SYSTEMD_SLICE=typesofants.slice \
    _TRANSPORT=stdout PRIORITY=7
} >"$work/config/export.txt"

docker run -d --name "$run_id" -v "$work/release:/service:ro" -v "$work/config:/config:ro" \
  ubuntu:22.04 sleep infinity >/dev/null
echo "installing systemd-journal-remote" >&2
docker exec "$run_id" bash -c 'apt-get update -qq && DEBIAN_FRONTEND=noninteractive \
  apt-get install -y -qq --no-install-recommends systemd-journal-remote >/dev/null' >&2
# run.sh makes the data directory Vector keeps its place in the journal in.
docker exec "$run_id" bash -c 'mkdir -p /journal /out /tmp/vector \
  && /lib/systemd/systemd-journal-remote --output=/journal/test.journal /config/export.txt'
docker exec -d "$run_id" /service/vector --config /config/journald.yaml --config /config/out.yaml

kept() { docker exec "$run_id" cat /out/kept.json 2>/dev/null | jq -r .message | sort | tr '\n' ' '; }
want="kernel-debug service-debug unit-error unit-info unit-warning "
got=""
for _ in $(seq 1 100); do
  got="$(kept || true)"
  if [[ "$got" == "$want" ]]; then
    break
  fi
  sleep 0.2
done
[[ "$got" == "$want" ]] || fail "journald.yaml keeps [$got], not [$want]"

echo "ant-lumberjack: journald.yaml" >&2
