#!/bin/bash

set -euo pipefail

config_dir="${CONFIG_DIR:-.}"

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
    --web.listen-address=:${ANT_MONITOR_PRIMARY_PORT} \
    --storage.tsdb.retention.time=30d \
    --storage.tsdb.path=$PERSIST_DIR/prometheus-data" \
  -exec-reload-signal SIGHUP \
  -exec-kill-signal SIGTERM
