#!/bin/bash

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"

export HEADSCALE_BIN="headscale"
export CONFIG_DIR="$repository_root/projects/ant-switchboard"
export ANT_SWITCHBOARD_URL="https://localhost:$ANT_SWITCHBOARD_PORT"

# A certificate for localhost, made once. Deployed, it's the gateway's wildcard.
export TYPESOFANTS_SECRET_DIR="$PERSIST_DIR/secrets"
if [[ ! -f "$TYPESOFANTS_SECRET_DIR/tls_cert.secret" ]]; then
  mkdir -p "$TYPESOFANTS_SECRET_DIR"
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=localhost" \
    -addext "subjectAltName=DNS:localhost" \
    -keyout "$TYPESOFANTS_SECRET_DIR/tls_key.secret" -out "$TYPESOFANTS_SECRET_DIR/tls_cert.secret"
fi

exec "$repository_root/projects/ant-switchboard/.anthill/run.sh"
