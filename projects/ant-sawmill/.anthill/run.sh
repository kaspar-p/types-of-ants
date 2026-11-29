#!/bin/bash

set -euo pipefail

echo "Starting service..."
exec "${BIN:-./loki}" \
  -config.file="${CONFIG_DIR:-.}/loki.yaml" \
  -config.expand-env=true
