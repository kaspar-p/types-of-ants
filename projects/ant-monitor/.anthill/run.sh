#!/bin/bash

set -euo pipefail

config_dir="${CONFIG_DIR:-.}"

# Mutual TLS once it has callers, each by name. exporter-toolkit reads this file, the certificate
# and the roots again for every connection, so a renewed certificate needs nothing.
web=""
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
  web="--web.config.file=$PERSIST_DIR/web.yml"
fi

echo "Starting service..."
# consul-template follows projects' alert rules in Consul, rewrites them and has Prometheus reload
# them.
exec "${CONSUL_TEMPLATE_BIN:-./consul-template}" \
  -consul-addr "127.0.0.1:$ANT_MATCHMAKER_HTTP_PORT" \
  -template "$config_dir/prometheus.yml.ctmpl:$PERSIST_DIR/prometheus.yml" \
  -template "$config_dir/alerts.yaml.ctmpl:$PERSIST_DIR/alerts.yaml" \
  -exec "${BIN:-./prometheus} \
    --config.file=$PERSIST_DIR/prometheus.yml \
    --web.enable-admin-api \
    --web.listen-address=:${PRIMARY_PORT} \
    --storage.tsdb.retention.time=30d \
    --storage.tsdb.path=$PERSIST_DIR/prometheus-data \
    $web" \
  -exec-reload-signal SIGHUP \
  -exec-kill-signal SIGTERM
