#!/bin/bash

# Runs ant-siren as run.sh starts it, its email to a throwaway Mailpit and its Discord messages to a
# fake webhook, and checks what arrives at each: one per cause, listing every instance it's on.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
project="$(cd "$tests_dir/.." && pwd)"
work="$(mktemp -d)"
mailpit="ant-siren-test-mailpit-$$"
trap 'kill "${alertmanager_pid:-}" "${discord_pid:-}" 2>/dev/null; docker rm --force "$mailpit" >/dev/null 2>&1; rm -rf "$work"' EXIT

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
arch="$(uname -m | sed -e 's/x86_64/amd64/' -e 's/aarch64/arm64/')"
make -C "$project" release PROMETHEUS_OS="$os" PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$project/dev-fs/bin" >&2

free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("", 0)); print(s.getsockname()[1])'; }
smtp_port="$(free_port)"
mailpit_port="$(free_port)"
docker run --detach --name "$mailpit" -p "$smtp_port:1025" -p "$mailpit_port:8025" \
  axllent/mailpit:v1.27 >/dev/null
mailpit_api="http://127.0.0.1:$mailpit_port/api/v1"
until curl -sf "$mailpit_api/info" >/dev/null; do sleep 0.2; done

# The config as deployed, to Mailpit, grouping in a second rather than half a minute.
mkdir "$work/template" "$work/secrets"
sed -e "s|smtp_smarthost: .*|smtp_smarthost: \"127.0.0.1:$smtp_port\"|" \
  -e 's|smtp_require_tls: .*|smtp_require_tls: false|' \
  -e '/smtp_auth_/d' \
  -e 's|group_wait: .*|group_wait: 1s|' \
  "$project/alertmanager.yml" >"$work/template/alertmanager.yml"
echo test >"$work/secrets/mailjet_api_key.secret"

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

# Each email's subject and text, once Mailpit has held the same number for a few seconds.
emails() {
  local count=-1 now
  while true; do
    sleep 3
    now="$(curl -sf "$mailpit_api/messages" | jq .total)"
    [[ "$now" == "$count" ]] && break
    count="$now"
  done
  curl -sf "$mailpit_api/messages" | jq -r '.messages[].ID' | while read -r id; do
    curl -sf "$mailpit_api/message/$id" | jq '{subject: .Subject, text: .Text}'
  done | jq -s .
}

# Each Discord message, as its JSON, which emails() has already waited for.
discord_messages() {
  find "$work/discord" -name '*.json' -exec cat {} + | jq -s .
}

# Clears both, for the next case.
forget() {
  curl -sf -X DELETE "$mailpit_api/messages" >/dev/null
  rm -f "$work/discord"/*.json
}

echo "ant-siren: one cause on two hosts is one email listing both" >&2
fire '[
  {"labels": {"alertname": "host.log.errors", "severity": "critical", "instance": "antworker004", "service": "ssh"},
   "annotations": {"summary": "antworker004 logged 3 errors from ssh in 10 minutes"}},
  {"labels": {"alertname": "host.log.errors", "severity": "critical", "instance": "antworker006", "service": "ssh"},
   "annotations": {"summary": "antworker006 logged 2 errors from ssh in 10 minutes"}}
]'
sent="$(emails)"
if [[ "$(jq length <<<"$sent")" != 1 ]] ||
  ! jq -e '.[0].text | contains("antworker004") and contains("antworker006")' <<<"$sent" >/dev/null; then
  jq -r '.[].subject' <<<"$sent" >&2
  failed+=("one email per cause")
fi
posted="$(discord_messages)"
if [[ "$(jq length <<<"$posted")" != 1 ]] ||
  ! jq -e 'tostring | contains("antworker004") and contains("antworker006")' <<<"$posted" >/dev/null; then
  jq . <<<"$posted" >&2
  failed+=("one Discord message per cause")
fi
forget

echo "ant-siren: two causes are two emails" >&2
fire '[
  {"labels": {"alertname": "ant-gateway.log.errors", "severity": "critical", "instance": "antworker004", "role": "prod"},
   "annotations": {"summary": "ant-gateway logged 1 errors"}},
  {"labels": {"alertname": "ant-sawmill.log.errors", "severity": "critical", "instance": "antworker004", "role": "prod"},
   "annotations": {"summary": "ant-sawmill logged 1 errors"}}
]'
sent="$(emails)"
if [[ "$(jq length <<<"$sent")" != 2 ]]; then
  jq -r '.[].subject' <<<"$sent" >&2
  failed+=("an email per cause")
fi
if [[ "$(discord_messages | jq length)" != 2 ]]; then
  failed+=("a Discord message per cause")
fi

if ((${#failed[@]})); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
