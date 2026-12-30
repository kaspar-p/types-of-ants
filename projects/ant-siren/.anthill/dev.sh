#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
project="$repository_root/projects/ant-siren"

# Homebrew has no Alertmanager, so dev builds this machine's from the same release.
os="$(uname -s | tr '[:upper:]' '[:lower:]')"
arch="$(uname -m | sed -e 's/x86_64/amd64/' -e 's/aarch64/arm64/')"
make -C "$project" release PROMETHEUS_OS="$os" PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$project/dev-fs/bin" >&2

# Dev's email goes to Mailpit, which keeps every message for http://localhost:8025 and sends none.
if [[ -z "$(docker ps --quiet --filter name=^ant-siren-mailpit$)" ]]; then
  docker rm --force ant-siren-mailpit >/dev/null 2>&1 || true
  docker run --detach --name ant-siren-mailpit -p 1025:1025 -p 8025:8025 axllent/mailpit:v1.27 >/dev/null
fi
# A template of its own: run.sh renders into PERSIST_DIR, which ah dev sets to dev-fs too. Dev posts
# nothing to Discord, so its webhook's URL is a dummy.
mkdir -p "$project/dev-fs/template"
sed -e 's|smtp_smarthost: .*|smtp_smarthost: "localhost:1025"|' \
  -e 's|smtp_require_tls: .*|smtp_require_tls: false|' \
  -e '/smtp_auth_/d' \
  -e '/discord_configs:/,/send_resolved:/d' \
  "$project/alertmanager.yml" >"$project/dev-fs/template/alertmanager.yml"
echo "Email to http://localhost:8025, not Mailjet, and nothing to Discord" >&2

export BIN="$project/dev-fs/bin/alertmanager"
export CONFIG_DIR="$project/dev-fs/template"
export ANT_SIREN_URL="http://localhost:$PRIMARY_PORT"
exec "$project/.anthill/run.sh"
