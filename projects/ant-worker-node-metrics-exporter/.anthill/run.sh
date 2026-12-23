#!/bin/bash

set -euo pipefail

# slabinfo reads /proc/slabinfo, which only root can: what holds the kernel's unreclaimable slab,
# that meminfo has only as one number. vmstat's fields are its default's and zswap's, the pages it
# compresses into memory instead of writing them to the swap device.
exec "${BIN:-./node_exporter}" \
  --web.listen-address=":$METRICS_PORT" \
  --collector.systemd \
  --collector.slabinfo \
  --collector.vmstat.fields='^(oom_kill|pgpg|pswp|zswp|pg.*fault).*'
