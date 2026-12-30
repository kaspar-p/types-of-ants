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
configs+=(--config "$PERSIST_DIR/roles.yaml")
# Projects' logs that are metrics, from Consul.
configs+=(--config "$PERSIST_DIR/log-metrics.yaml")

mkdir -p "$PERSIST_DIR/vector"

# sink.yaml and vector.yaml hold this host's key: what consul-template renders is readable only by
# the service. It keeps an existing file's mode, so that's set too.
umask 077
for file in sink.yaml vector.yaml; do
  touch "$PERSIST_DIR/$file"
  chmod 600 "$PERSIST_DIR/$file"
done

echo "Starting service..."
# consul-template follows Consul: ant-sawmill for the sink, this host's services for their roles,
# and projects' log metrics. It rewrites what changed and has Vector reload it.
exec "${CONSUL_TEMPLATE_BIN:-./consul-template}" \
  -consul-addr "127.0.0.1:$ANT_MATCHMAKER_HTTP_PORT" \
  -template "$config_dir/vector.yaml.ctmpl:$PERSIST_DIR/vector.yaml" \
  -template "$config_dir/sink.yaml.ctmpl:$PERSIST_DIR/sink.yaml" \
  -template "$config_dir/roles.yaml.ctmpl:$PERSIST_DIR/roles.yaml" \
  -template "$config_dir/log-metrics.yaml.ctmpl:$PERSIST_DIR/log-metrics.yaml" \
  -exec "${VECTOR_BIN:-./vector} ${configs[*]}" \
  -exec-reload-signal SIGHUP \
  -exec-kill-signal SIGTERM
