#!/bin/bash

set -euo pipefail

# The config with the Mailjet username filled in, readable only by the service.
umask 077
mkdir -p "$PERSIST_DIR"
config="$PERSIST_DIR/alertmanager.yml"
sed -e "s|{{MAILJET_API_KEY}}|$(cat "$TYPESOFANTS_SECRET_DIR/mailjet_api_key.secret")|" \
  -e "s|{{SECRETS_DIR}}|$TYPESOFANTS_SECRET_DIR|" \
  "${CONFIG_DIR:-.}/alertmanager.yml" >"$config"

echo "Starting service..."
# One instance, so no cluster port. Silences and what was sent survive restarts in the storage.
exec "${BIN:-./alertmanager}" \
  --config.file="$config" \
  --storage.path="$PERSIST_DIR/alertmanager-data" \
  --web.listen-address=":$PRIMARY_PORT" \
  --web.external-url="${ANT_SIREN_URL:-https://ant-siren.typesofants.org}" \
  --cluster.listen-address=""
