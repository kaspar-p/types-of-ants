#!/bin/bash

set -euo pipefail

# ant-gateway's nginx sends its access log here as syslog, see its nginx.conf. The format must
# match the ant_gateway_metrics log_format there.
config="$PERSIST_DIR/nginxlog-exporter.yml"
mkdir -p "$PERSIST_DIR"
cat > "$config" <<YAML
listen:
  port: $METRICS_PORT
  metrics_endpoint: "/metrics"

namespaces:
  - name: gateway
    format: "\$proxy_host [\$time_local] \"\$request\" \$status \$body_bytes_sent \$request_length \$upstream_response_time \$request_time"
    source:
      syslog:
        listen_address: "udp://0.0.0.0:$PRIMARY_PORT"
        format: "rfc3164"
        tags: ["nginx"]
    # The route's upstream, e.g. ant_on_the_web_prod: per app even where apps share a domain.
    relabel_configs:
      - target_label: app
        from: proxy_host
    histogram_buckets: [.005, .01, .025, .05, .1, .25, .5, 1, 2.5, 5, 10]
YAML

exec "${BIN:-./prometheus-nginxlog-exporter}" -config-file "$config"
