#!/bin/bash

# Runs ant-siren as run.sh starts it, with only the secrets it declares, its Discord messages to a
# fake webhook, and checks what arrives: one per cause, listing every instance it's on.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project="$(cd "$tests_dir/.." && pwd)"
work="$(mktemp -d)"
trap 'kill "${alertmanager_pid:-}" "${discord_pid:-}" 2>/dev/null; rm -rf "$work"' EXIT

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
arch="$(uname -m | sed -e 's/x86_64/amd64/' -e 's/aarch64/arm64/')"
make -C "$project" release PROMETHEUS_OS="$os" PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$project/dev-fs/bin" >&2

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }

# The config as deployed, grouping in a second rather than half a minute.
mkdir "$work/template" "$work/secrets"
sed -e 's|group_wait: .*|group_wait: 1s|' \
  "$project/alertmanager.yml" >"$work/template/alertmanager.yml"

# Discord's webhook, keeping each message it's sent as a file.
mkdir "$work/discord"
discord_port="$(free_port)"
python3 -I -c '
import http.server, sys, uuid
class Webhook(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        open(f"{sys.argv[2]}/{uuid.uuid4()}.json", "wb").write(body)
        self.send_response(204)
        self.end_headers()
    def log_message(self, *args):
        pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), Webhook).serve_forever()
' "$discord_port" "$work/discord" &
discord_pid=$!
echo "http://127.0.0.1:$discord_port/api/webhooks/1/test" >"$work/secrets/ant_siren_discord_webhook_url.secret"
port="$(free_port)"
PRIMARY_PORT="$port" PERSIST_DIR="$work/persist" CONFIG_DIR="$work/template" \
  TYPESOFANTS_SECRET_DIR="$work/secrets" BIN="$project/dev-fs/bin/alertmanager" \
  ANT_SIREN_URL="http://127.0.0.1:$port" "$project/.anthill/run.sh" >"$work/alertmanager.log" 2>&1 &
alertmanager_pid=$!
until curl -sf "http://127.0.0.1:$port/-/ready" >/dev/null; do sleep 0.2; done

failed=()

# Sends the alerts in JSON array $1, as ant-monitor does.
fire() {
  curl -sf -X POST -H 'Content-Type: application/json' --data "$1" \
    "http://127.0.0.1:$port/api/v2/alerts" >/dev/null
}

# Each Discord message, as its JSON, once Alertmanager has heard back from Discord once for every
# group it holds: the groups are what's under test, so a wrong grouping still gets its messages
# counted. The dispatcher groups alerts a moment after they're received.
discord_messages() {
  local api="http://127.0.0.1:$port" groups
  until [[ "$(curl -sf "$api/api/v2/alerts/groups" | jq '[.[].alerts | length] | add // 0')" == \
    "$(curl -sf "$api/api/v2/alerts" | jq length)" ]]; do
    sleep 0.2
  done
  groups="$(curl -sf "$api/api/v2/alerts/groups" | jq length)"
  until [[ "$(curl -sf "$api/metrics" |
    awk '/^alertmanager_notification_latency_seconds_count\{.*integration="discord"/ { print $2 }')" == "$groups" ]]; do
    sleep 0.2
  done
  find "$work/discord" -name '*.json' -exec cat {} + | jq -s .
}

# Clears them, for the next case.
forget() {
  rm -f "$work/discord"/*.json
}

echo "ant-siren: one cause on two hosts is one message listing both" >&2
fire '[
  {"labels": {"alertname": "host.log.errors", "severity": "critical", "instance": "antworker004", "service": "ssh"},
   "annotations": {"summary": "antworker004 logged 3 errors from ssh in 10 minutes"}},
  {"labels": {"alertname": "host.log.errors", "severity": "critical", "instance": "antworker006", "service": "ssh"},
   "annotations": {"summary": "antworker006 logged 2 errors from ssh in 10 minutes"}}
]'
posted="$(discord_messages)"
if [[ "$(jq length <<<"$posted")" != 1 ]] ||
  ! jq -e 'tostring | contains("antworker004") and contains("antworker006")' <<<"$posted" >/dev/null; then
  jq . <<<"$posted" >&2
  failed+=("one Discord message per cause")
fi
forget

echo "ant-siren: two causes are two messages" >&2
fire '[
  {"labels": {"alertname": "ant-gateway.log.errors", "severity": "critical", "instance": "antworker004", "role": "prod"},
   "annotations": {"summary": "ant-gateway logged 1 errors"}},
  {"labels": {"alertname": "ant-sawmill.log.errors", "severity": "critical", "instance": "antworker004", "role": "prod"},
   "annotations": {"summary": "ant-sawmill logged 1 errors"}}
]'
if [[ "$(discord_messages | jq length)" != 2 ]]; then
  failed+=("a Discord message per cause")
fi

echo "ant-siren: with only the secrets it declares, it logs no errors" >&2
if grep -i error "$work/alertmanager.log" >&2; then
  failed+=("no errors")
fi

if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
