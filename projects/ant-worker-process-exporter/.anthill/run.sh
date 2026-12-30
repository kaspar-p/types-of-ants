#!/bin/bash

set -euo pipefail

# Mutual TLS once it has callers, each by name. exporter-toolkit reads this file, the certificate
# and the roots again for every connection, so a renewed certificate needs nothing. The same as
# ant-siren's until each identity's web.yml is written once (#3362).
web=()
if [[ -n "${TYPESOFANTS_TLS_CALLERS:-}" ]]; then
  mkdir -p "$PERSIST_DIR"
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
  web=(-web.config.file="$PERSIST_DIR/web.yml")
fi

# Per-thread series and smaps' proportional memory are left out: thread names multiply the series,
# and reading every process's smaps each scrape costs the hosts' small CPUs.
exec "${BIN:-./process-exporter}" \
  -web.listen-address=":$METRICS_PORT" \
  -config.path="${CONFIG_DIR:-.}/process-exporter.yaml" \
  -threads=false \
  -gather-smaps=false \
  ${web[@]+"${web[@]}"}
