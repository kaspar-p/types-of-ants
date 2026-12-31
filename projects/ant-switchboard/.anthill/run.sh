#!/bin/bash

set -euo pipefail

mkdir -p "$PERSIST_DIR"

# headscale reads HEADSCALE_ variables over config.yaml.
export HEADSCALE_SERVER_URL="$ANT_SWITCHBOARD_URL"
export HEADSCALE_LISTEN_ADDR="0.0.0.0:$PRIMARY_PORT"
# Plain HTTP, so on loopback alone: ant-bouncer serves it to ant-monitor over mutual TLS.
export HEADSCALE_METRICS_LISTEN_ADDR="127.0.0.1:$METRICS_PORT"
export HEADSCALE_TLS_CERT_PATH="$TYPESOFANTS_SECRET_DIR/tls_cert.secret"
export HEADSCALE_TLS_KEY_PATH="$TYPESOFANTS_SECRET_DIR/tls_key.secret"
# Made on first start, and every node's identity hangs on them: they stay across deploys.
export HEADSCALE_DATABASE_SQLITE_PATH="$PERSIST_DIR/db.sqlite"
export HEADSCALE_NOISE_PRIVATE_KEY_PATH="$PERSIST_DIR/noise_private.key"
export HEADSCALE_DERP_SERVER_PRIVATE_KEY_PATH="$PERSIST_DIR/derp_server_private.key"
export HEADSCALE_UNIX_SOCKET="$PERSIST_DIR/headscale.sock"
export HEADSCALE_POLICY_PATH="${CONFIG_DIR:-.}/policy.json"

exec "${HEADSCALE_BIN:-./headscale}" serve --config "${CONFIG_DIR:-.}/config.yaml"
