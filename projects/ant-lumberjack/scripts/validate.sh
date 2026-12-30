#!/bin/bash

# Checks a project's observability file $2, its anthill.json field $1, against ant-lumberjack's
# config as deployed: log_metrics, that it parses and its transforms connect. `anthill build` runs
# it, the tests are tests/run.sh's.

set -euo pipefail

if [[ "$1" != "log_metrics" ]]; then
  echo "ant-lumberjack loads no $1" >&2
  exit 1
fi

scripts_dir="$(cd "$(dirname "$0")" && pwd)"
rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT

"$scripts_dir/render.sh" "$rendered"

exec vector validate --no-environment "$rendered/vector.yaml" "$scripts_dir/../docker.yaml" "$2"
