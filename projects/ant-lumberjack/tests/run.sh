#!/bin/bash

# Runs the Vector unit tests in tests/ against the config as deployed, rendered with placeholders.

set -euo pipefail

project_dir="$(cd "$(dirname "$0")/.." && pwd)"
rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT

sed -e "s|{{ env \"PERSIST_DIR\" }}|$rendered|" -e 's|{{ env "METRICS_PORT" }}|3269|' \
  "$project_dir/vector.yaml.ctmpl" >"$rendered/vector.yaml"

exec vector test "$rendered/vector.yaml" "$project_dir"/log-metrics/*.yaml "$project_dir"/tests/*.yaml
