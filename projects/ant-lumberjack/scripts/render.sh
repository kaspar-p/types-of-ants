#!/bin/bash

# Renders vector.yaml.ctmpl into the directory $1 with placeholders, for checking projects' log
# metrics against the config as deployed. Their own transforms read from its `labeled`.

set -euo pipefail

project_dir="$(cd "$(dirname "$0")/.." && pwd)"

sed -e "s|{{ env \"PERSIST_DIR\" }}|$1|" -e 's|{{ env "METRICS_PORT" }}|3269|' \
  "$project_dir/vector.yaml.ctmpl" >"$1/vector.yaml"
