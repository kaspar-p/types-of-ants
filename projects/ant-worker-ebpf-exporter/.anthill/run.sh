#!/bin/bash

set -euo pipefail

# ebpf_exporter sends OpenTelemetry traces of the kernel's events to an OTLP collector at
# localhost:4318 unless told otherwise, and logs each failure: there's no collector.
export OTEL_TRACES_EXPORTER=none

# Each program is <name>.bpf.o with <name>.yaml beside it, saying how its maps become metrics.
exec "${BIN:-./ebpf_exporter}" \
  --web.listen-address=":$METRICS_PORT" \
  --config.dir="${CONFIG_DIR:-.}" \
  --config.names=slab
