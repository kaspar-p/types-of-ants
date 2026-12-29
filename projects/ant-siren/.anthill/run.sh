#!/bin/bash

set -euo pipefail

# The config with the Mailjet username filled in, readable only by the service.
umask 077
mkdir -p "$PERSIST_DIR"
config="$PERSIST_DIR/alertmanager.yml"
sed -e "s|{{MAILJET_API_KEY}}|$(cat "$TYPESOFANTS_SECRET_DIR/mailjet_api_key.secret")|" \
  -e "s|{{SECRETS_DIR}}|$TYPESOFANTS_SECRET_DIR|" \
  "${CONFIG_DIR:-.}/alertmanager.yml" >"$config"

# Mutual TLS once it has callers, each by name. exporter-toolkit reads this file, the certificate
# and the roots again for every connection, so a renewed certificate needs nothing.
web=()
if [[ -n "${TYPESOFANTS_TLS_CALLERS:-}" ]]; then
  {
    echo "tls_server_config:"
    echo "  cert_file: $TYPESOFANTS_TLS_DIR/cert.pem"
    echo "  key_file: $TYPESOFANTS_TLS_DIR/key.pem"
    echo "  client_ca_file: $TYPESOFANTS_TLS_DIR/roots.pem"
    echo "  client_auth_type: RequireAndVerifyClientCert"
    echo "  client_allowed_sans:"
    for caller in ${TYPESOFANTS_TLS_CALLERS//,/ }; do
      echo "    - $caller"
    done
  } >"$PERSIST_DIR/web.yml"
  web=(--web.config.file="$PERSIST_DIR/web.yml")
fi

echo "Starting service..."
# One instance, so no cluster port. Silences and what was sent survive restarts in the storage.
exec "${BIN:-./alertmanager}" \
  --config.file="$config" \
  --storage.path="$PERSIST_DIR/alertmanager-data" \
  --web.listen-address=":$PRIMARY_PORT" \
  --web.external-url="${ANT_SIREN_URL:-https://ant-siren.typesofants.org}" \
  --cluster.listen-address="" \
  ${web[@]+"${web[@]}"}
