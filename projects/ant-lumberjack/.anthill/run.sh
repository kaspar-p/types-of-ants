#!/bin/bash

set -euo pipefail

config_dir="${CONFIG_DIR:-.}"

# ant-sawmill runs in prod and keeps every environment's logs, dev has its own.
if [[ "$TYPESOFANTS_ENV" == "dev" ]]; then
  export SAWMILL_ROLE="dev"
else
  export SAWMILL_ROLE="prod"
fi

configs=(--config "$PERSIST_DIR/vector.yaml" --config "$config_dir/docker.yaml")
# A Mac in dev has no journal.
if command -v journalctl >/dev/null; then
  configs+=(--config "$config_dir/journald.yaml")
fi
configs+=(--config "$PERSIST_DIR/sink.yaml")
# Projects' logs that are metrics, one file each.
configs+=(--config-dir "$config_dir/log-metrics")

mkdir -p "$PERSIST_DIR/vector"

echo "Starting service..."
# consul-template follows ant-sawmill in Consul, rewrites the sink and has Vector reload it.
exec "${CONSUL_TEMPLATE_BIN:-./consul-template}" \
  -consul-addr "127.0.0.1:$ANT_MATCHMAKER_HTTP_PORT" \
  -template "$config_dir/vector.yaml.ctmpl:$PERSIST_DIR/vector.yaml" \
  -template "$config_dir/sink.yaml.ctmpl:$PERSIST_DIR/sink.yaml" \
  -exec "${VECTOR_BIN:-./vector} ${configs[*]}" \
  -exec-reload-signal SIGHUP \
  -exec-kill-signal SIGTERM
