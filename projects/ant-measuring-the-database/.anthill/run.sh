#!/bin/bash

set -euo pipefail

# Its identity's directory, which ant-host-agent's unit names, and the name its certificate
# carries, the role it logs in to each database as.
tls_dir="${TYPESOFANTS_TLS_DIR:?TYPESOFANTS_TLS_DIR}"
name="$(openssl x509 -in "$tls_dir/cert.pem" -noout -subject -nameopt RFC2253 |
  sed -n 's/^subject=.*CN=\([^,]*\).*/\1/p')"
[[ -n "$name" ]] || { echo "$tls_dir/cert.pem names no one" >&2 && exit 1; }

sed -i "s|username: to-be-replaced|username: $name|" ./postgres_exporter.yml
sed -i "s|to-be-replaced/|$tls_dir/|" ./postgres_exporter.yml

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
  web=(--web.config.file="$PERSIST_DIR/web.yml")
fi

exec "${BIN:-./postgres_exporter}" \
  --web.listen-address=":${PRIMARY_PORT}" \
  ${web[@]+"${web[@]}"}
