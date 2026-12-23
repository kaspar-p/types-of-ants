#!/bin/bash

set -euo pipefail

# Per-thread series and smaps' proportional memory are left out: thread names multiply the series,
# and reading every process's smaps each scrape costs the hosts' small CPUs.
exec "${BIN:-./process-exporter}" \
  -web.listen-address=":$METRICS_PORT" \
  -config.path="${CONFIG_DIR:-.}/process-exporter.yaml" \
  -threads=false \
  -gather-smaps=false
