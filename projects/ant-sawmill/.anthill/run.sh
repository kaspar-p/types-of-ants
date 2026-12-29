#!/bin/bash

set -euo pipefail

# Mutual TLS once it has callers, any certificate from our roots: Loki can't check callers' names,
# ant-gateway checks them on its route. dskit reads the certificate and key again on every
# handshake, the roots only at start, so reload.sh restarts it when they change, comparing them
# with the copy made here.
tls=()
if [[ -n "${TYPESOFANTS_TLS_CALLERS:-}" ]]; then
  cp "$TYPESOFANTS_TLS_DIR/roots.pem" "$PERSIST_DIR/roots.started.pem"
  tls=(
    -server.http-tls-cert-path="$TYPESOFANTS_TLS_DIR/cert.pem"
    -server.http-tls-key-path="$TYPESOFANTS_TLS_DIR/key.pem"
    -server.http-tls-ca-path="$TYPESOFANTS_TLS_DIR/roots.pem"
    -server.http-tls-client-auth=RequireAndVerifyClientCert
  )
fi

echo "Starting service..."
exec "${BIN:-./loki}" \
  -config.file="${CONFIG_DIR:-.}/loki.yaml" \
  -config.expand-env=true \
  ${tls[@]+"${tls[@]}"}
