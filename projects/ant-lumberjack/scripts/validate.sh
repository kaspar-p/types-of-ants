#!/bin/bash

# Checks a project's log metrics, the file $1, against ant-lumberjack's config as deployed: that it
# parses and its transforms connect. `anthill build` runs it, the tests are tests/run.sh's.

set -euo pipefail

scripts_dir="$(cd "$(dirname "$0")" && pwd)"
rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT

"$scripts_dir/render.sh" "$rendered"

exec vector validate --no-environment "$rendered/vector.yaml" "$scripts_dir/../docker.yaml" "$1"
