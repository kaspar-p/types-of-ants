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

exec "${BIN:-./postgres_exporter}" \
  --web.listen-address=":${PRIMARY_PORT}"
