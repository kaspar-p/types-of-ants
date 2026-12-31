#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
project="$repository_root/projects/ant-siren"

# Homebrew has no Alertmanager, so dev builds this machine's from the same release.
os="$(uname -s | tr '[:upper:]' '[:lower:]')"
arch="$(uname -m | sed -e 's/x86_64/amd64/' -e 's/aarch64/arm64/')"
make -C "$project" release PROMETHEUS_OS="$os" PROMETHEUS_ARCH="$arch" \
  BUILD_OUTPUT_DIR="$project/dev-fs/bin" >&2

# A template of its own: run.sh renders into PERSIST_DIR, which ah dev sets to dev-fs too. Dev posts
# nothing to Discord, so its webhook's URL is a dummy.
mkdir -p "$project/dev-fs/template"
sed -e '/discord_configs:/,/send_resolved:/d' \
  "$project/alertmanager.yml" >"$project/dev-fs/template/alertmanager.yml"
echo "Nothing to Discord: dev's alerts show only at http://localhost:$PRIMARY_PORT" >&2

export BIN="$project/dev-fs/bin/alertmanager"
export CONFIG_DIR="$project/dev-fs/template"
export ANT_SIREN_URL="http://localhost:$PRIMARY_PORT"
exec "$project/.anthill/run.sh"
