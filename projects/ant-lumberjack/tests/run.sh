#!/bin/bash

# Runs every project's log metrics tests (anthill.json observability.log_metrics, its tests next to
# it as <name>.test.yaml) against ant-lumberjack's config as deployed.

set -euo pipefail

tests_dir="$(cd "$(dirname "$0")" && pwd)"
projects_dir="$(cd "$tests_dir/../.." && pwd)"
rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT

"$tests_dir/../scripts/render.sh" "$rendered"

for manifest in "$projects_dir"/*/anthill.json; do
  log_metrics="$(jq -r '.observability.log_metrics // empty' "$manifest")"
  if [[ -z "$log_metrics" ]]; then
    continue
  fi
  project_dir="$(dirname "$manifest")"
  echo "$(basename "$project_dir"): $log_metrics" >>/dev/stderr
  vector test "$rendered/vector.yaml" "$project_dir/$log_metrics" \
    "$project_dir/${log_metrics%.yaml}.test.yaml"
done
