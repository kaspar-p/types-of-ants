#!/bin/bash

set -euo pipefail

# slabinfo reads /proc/slabinfo, which only root can: what holds the kernel's unreclaimable slab,
# that meminfo has only as one number.
exec "${BIN:-./node_exporter}" \
  --web.listen-address=":$METRICS_PORT" \
  --collector.systemd \
  --collector.slabinfo
