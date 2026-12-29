#!/bin/bash

set -euo pipefail

# With its certificate, as ant-host-agent starts it, the API is mutual TLS on the host's private
# address, on the same port as plain HTTP on 127.0.0.1: Prometheus and the laptop call it from
# other hosts, the host's own services here. Consul checks only that a caller's certificate is from
# the roots, there's no allowlist of names without ACLs. auto_reload_config serves the certificate
# spiffe-helper renames over the old one every 2 days, without a restart. Without one, as installed
# by hand on a new host before its ant-notary-agent has a certificate, it serves 127.0.0.1 alone.
tls_flags=()
if [[ -n "${TYPESOFANTS_TLS_DIR:-}" ]]; then
  tls_flags=(-hcl "
    addresses { https = \"{{ GetPrivateIP }}\" }
    ports { https = $ANT_MATCHMAKER_HTTP_PORT }
    auto_reload_config = true
    tls {
      https {
        ca_file = \"$TYPESOFANTS_TLS_DIR/roots.pem\"
        cert_file = \"$TYPESOFANTS_TLS_DIR/cert.pem\"
        key_file = \"$TYPESOFANTS_TLS_DIR/key.pem\"
        verify_incoming = true
      }
    }")
fi

# macOS's bash 3.2, which `ah dev` runs this with, calls an empty array unbound.
exec ${BIN:-./consul} agent \
  -config-format=hcl \
  -config-file=./consul.hcl \
  -config-file="$TYPESOFANTS_SECRET_DIR/consul_gossip_encryption_key.secret" \
  -config-dir=./conf.d \
  -data-dir="$PERSIST_DIR/consul-data" \
  -http-port="$ANT_MATCHMAKER_HTTP_PORT" \
  -serf-lan-port="$ANT_MATCHMAKER_GOSSIP_PORT" \
  -server-port="$ANT_MATCHMAKER_SERVER_PORT" \
  ${tls_flags[@]+"${tls_flags[@]}"} \
  $ANT_MATCHMAKER_SERVER_FLAGS \
  $ANT_MATCHMAKER_RETRY_JOIN_FLAGS
