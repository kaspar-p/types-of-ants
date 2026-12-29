#!/bin/bash

# The metrics ant-lumberjack exports, read from its /metrics: the rendered vector.yaml and
# roles.yaml in the directory $1, with one host error line fed in. A counter carries no timestamp,
# or Prometheus stamps every scrape with its last line's time and leaves it out of queries 5
# minutes after it, so a quiet counter vanishes and comes back as new with all it ever counted:
# ant-measuring-the-database.log.errors said 24 errors on antworker006 for 6.

set -euo pipefail

rendered="$1"
work="$(mktemp -d)"
vector_pid=""
cleanup() {
  if [[ -n "$vector_pid" ]]; then
    kill "$vector_pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])')"
mkdir -p "$work/vector"
sed -e "s|^data_dir: .*|data_dir: \"$work/vector\"|" \
  -e "s|^\(    address: \"0.0.0.0:\)[0-9]*\"$|\1$port\"|" \
  "$rendered/vector.yaml" >"$work/vector.yaml"
grep -q "address: \"0.0.0.0:$port\"" "$work/vector.yaml" \
  || fail "vector.yaml's metrics sink isn't where the test points it at a free port"

cat >"$work/logs.yaml" <<'EOF'
sources:
  logs_test:
    type: demo_logs
    format: shuffle
    count: 1
    lines:
      - '{"message": "unit-error", "_SYSTEMD_UNIT": "logrotate.service", "_SYSTEMD_SLICE": "system.slice", "_TRANSPORT": "stdout", "PRIORITY": "3"}'
    decoding:
      codec: json
EOF

vector --quiet --config "$work/vector.yaml" --config "$rendered/roles.yaml" \
  --config "$work/logs.yaml" >"$work/vector.log" 2>&1 &
vector_pid=$!

line=""
for _ in $(seq 1 100); do
  line="$(curl -sf "http://127.0.0.1:$port/metrics" | grep '^ant_lumberjack_log_errors_total{' || true)"
  if [[ -n "$line" ]]; then
    break
  fi
  sleep 0.2
done
[[ -n "$line" ]] || fail "no ant_lumberjack_log_errors_total on /metrics: $(cat "$work/vector.log")"

# The exposition format's sample: a name with its labels, a value, then an optional timestamp.
[[ "$(awk '{ print NF }' <<<"$line")" == 2 ]] || fail "the error counter has a timestamp: $line"

echo "ant-lumberjack: metrics" >&2
